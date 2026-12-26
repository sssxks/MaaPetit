//! PC-side ADB field probe. The default invocation never sends input.
mod cast;
mod phone;
#[cfg(test)]
mod tests;

use anyhow::{Context, Result, ensure};
use clap::Parser;
use petit_hud::{self as hud, Center, ReticleCandidate};
use petit_onnx::{FishDetector, Reticle};
use std::{
    env,
    path::{Path, PathBuf},
};

#[derive(Parser)]
#[command(about = "通过 ADB 观察手机鱼影和鱼竿状态")]
struct Args {
    #[arg(long, default_value = "adb")]
    adb: PathBuf,
    /// 有鱼且鱼竿就绪时抛一次竿，消耗游戏体力
    #[arg(long)]
    cast: bool,
    /// 收线后将获得提示区域保存为 PNG，不覆盖已有文件
    #[arg(long)]
    result: Option<PathBuf>,
    /// 与项目模型配套的 ONNX Runtime 动态库
    #[arg(long)]
    runtime: Option<PathBuf>,
    #[arg(long, default_value = "resource")]
    resource: PathBuf,
}

fn runtime() -> PathBuf {
    if let Some(path) = env::var_os("ORT_DYLIB_PATH").filter(|p| !p.is_empty()) {
        return path.into();
    }
    env::var_os("MAAFW_BINARY_PATH")
        .filter(|p| !p.is_empty())
        .map_or_else(|| PathBuf::from(".build/native-dev/maafw"), PathBuf::from)
        .join(format!(
            "{}onnxruntime_maa{}",
            env::consts::DLL_PREFIX,
            env::consts::DLL_SUFFIX
        ))
}

struct Models {
    view: Vec<u8>,
    fish: FishDetector,
    reticle: Reticle,
}

impl Models {
    fn open(resource: &Path, library: &Path) -> Result<Self> {
        let path = library.canonicalize().with_context(|| {
            format!(
                "未找到 ONNX Runtime，请用 --runtime 指定动态库路径。当前路径为 {}",
                library.display()
            )
        })?;
        // Preload the trusted runtime before ORT initializes its global API.
        // Windows must resolve DirectML next to the DLL even outside the dev shell.
        #[cfg(windows)]
        let library = {
            use libloading::os::windows::{
                LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, Library,
            };
            // SAFETY: this is the same runtime the caller selected for ORT.
            // Keep its handle live until ORT owns a separate reference.
            unsafe {
                Library::load_with_flags(
                    &path,
                    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
                )
            }
        };
        #[cfg(not(windows))]
        // SAFETY: load the caller-selected runtime with ORT's usual search rules.
        let library = unsafe { libloading::Library::new(&path) };
        let library =
            library.with_context(|| format!("无法加载推理库及其依赖 {}", path.display()))?;
        // SAFETY: check only for the export. Never call the untyped symbol.
        unsafe { library.get::<*const std::ffi::c_void>("OrtGetApiBase") }
            .context("动态库缺少 OrtGetApiBase")?;
        ort::init_from(path)
            .context("加载 ONNX Runtime 失败")?
            .commit();
        Ok(Self {
            view: vec![0; hud::VIEW_BYTES],
            fish: FishDetector::load(resource).map_err(anyhow::Error::msg)?,
            reticle: Reticle::load(resource).map_err(anyhow::Error::msg)?,
        })
    }
}

impl cast::Vision for Models {
    fn prepare(&mut self, frame: &[u8]) -> Result<()> {
        hud::desktop_view(frame, &mut self.view).context("无法获取中心视口")
    }

    fn shadows(&mut self) -> Result<Vec<Center>> {
        let fish = self
            .fish
            .detect(&self.view, hud::detect_fish)
            .map_err(anyhow::Error::msg)?;
        Ok(fish.into_iter().map(hud::Fish::center).collect())
    }

    fn ring(&mut self) -> Result<Option<ReticleCandidate>> {
        self.reticle.locate(&self.view).map_err(anyhow::Error::msg)
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let args = Args::parse();
    let result = args.result.as_deref();
    if let Some(p) = result {
        ensure!(!p.try_exists()?, "结果文件已存在");
    }
    let mut vision = Models::open(&args.resource, &args.runtime.unwrap_or_else(runtime))?;
    let mut phone = phone::Phone::connect(&args.adb).await?;
    cast::run(&mut phone, &mut vision, args.cast, result).await?;
    Ok(())
}
