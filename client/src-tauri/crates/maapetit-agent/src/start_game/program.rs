use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
};
use windows::{core::HSTRING, Win32::System::Environment::ExpandEnvironmentStringsW};
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

pub(super) const GAME: &str = "hyg_cn";

pub(super) fn is_launcher(path: &Path) -> bool {
    path.file_name().is_some_and(|n| {
        n.eq_ignore_ascii_case("launcher.exe") || n.eq_ignore_ascii_case("hyp.exe")
    })
}

fn folder(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim().trim_matches('"');
    if raw.contains('\0') || raw.is_empty() {
        return None;
    }
    let value = HSTRING::from(raw);
    // SAFETY: value is NUL-terminated and the binding passes the output slice length.
    let mut output = vec![0u16; 32768];
    let size = unsafe { ExpandEnvironmentStringsW(&value, Some(&mut output)) } as usize;
    if size == 0 || size > output.len() {
        return None;
    }
    let path = PathBuf::from(String::from_utf16(&output[..size - 1]).ok()?);
    (path.is_absolute() && path.parent().is_some()).then_some(path)
}

fn nearby(game: &Path) -> impl Iterator<Item = PathBuf> + '_ {
    game.ancestors()
        .take(3)
        .filter(|p| p.parent().is_some())
        .map(|p| p.join("launcher.exe"))
}

#[derive(Default)]
struct Installs {
    complete: Vec<PathBuf>,
    incomplete: Vec<PathBuf>,
    other: Vec<PathBuf>,
    games: Vec<PathBuf>,
    partial_games: Vec<PathBuf>,
}

impl Installs {
    fn add(&mut self, install: Option<PathBuf>, game: Option<PathBuf>) {
        let candidates = match game.filter(|dir| dir.is_dir()) {
            Some(path) if path.join("PetitPlanet.exe").is_file() => {
                self.games.push(path);
                &mut self.complete
            }
            Some(path) => {
                self.partial_games.push(path);
                &mut self.incomplete
            }
            None => &mut self.other,
        };
        if let Some(dir) = install {
            candidates.push(dir.join("launcher.exe"));
        }
    }

    fn select(self) -> Option<PathBuf> {
        // Prefer HYP's registered executables over unrelated programs in a library.
        let mut seen = HashSet::new();
        self.complete
            .into_iter()
            .chain(self.incomplete)
            .chain(self.other)
            .chain(
                self.games
                    .iter()
                    .chain(&self.partial_games)
                    .flat_map(|p| nearby(p)),
            )
            .find(|path| seen.insert(path.clone()) && path.is_file())
    }
}

fn registered() -> Option<PathBuf> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let read = |key: &str, name: &str| -> Option<PathBuf> {
        let s: String = user.open_subkey(key).ok()?.get_value(name).ok()?;
        folder(&s)
    };
    let root = r"Software\miHoYo\HYP";
    let mut keys = vec!["1_1".to_owned()];
    if let Ok(key) = user.open_subkey(root) {
        keys.extend(key.enum_keys().filter_map(Result::ok));
    }
    keys.sort_by(|a, b| (a != "1_1", a).cmp(&(b != "1_1", b)));
    keys.dedup();
    let mut installs = Installs::default();
    for key in keys {
        let path = format!(r"{root}\{key}");
        installs.add(
            read(&path, "InstallPath"),
            read(&format!(r"{path}\{GAME}"), "GameInstallPath"),
        );
    }
    installs
        .select()
        .or_else(|| nearby(&read(r"Software\PetitPlanet Launcher", "")?).find(|p| p.is_file()))
}

fn legacy() -> Option<PathBuf> {
    let path = PathBuf::from(env::var_os("LOCALAPPDATA")?).join("PetitPlanet Launcher/config.ini");
    let config = fs::read_to_string(path).ok()?;
    config
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .skip_while(|line| !line.eq_ignore_ascii_case("[Download]"))
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("gameDir"))
        .and_then(|(_, path)| nearby(&folder(path)?).take(2).find(|p| p.is_file()))
}

pub(super) fn resolve(raw: &str) -> Result<PathBuf, &'static str> {
    if raw.is_empty() {
        return registered()
            .or_else(legacy)
            .ok_or("未找到米哈游官方启动器，请在启动游戏任务中选择 launcher.exe。");
    }
    let invalid = "请选择米哈游官方启动器 launcher.exe（或游戏目录内的 PetitPlanet.exe）。";
    let file = folder(raw).filter(|path| path.is_file()).ok_or(invalid)?;
    if is_launcher(&file) {
        return Ok(file);
    }
    if file
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("PetitPlanet.exe"))
    {
        return file
            .ancestors()
            .skip(1)
            .filter(|dir| dir.parent().is_some())
            .map(|dir| dir.join("launcher.exe"))
            .find(|p| p.is_file())
            .ok_or(invalid);
    }
    Err(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installed_game_wins_over_partial_and_unrelated_launchers() {
        let temp = tempfile::tempdir().unwrap();
        let mut installs = Installs::default();
        for n in ["unrelated", "partial", "full", "later"] {
            let base = temp.path().join(n);
            let game = base.join("games/PetitPlanet Game");
            fs::create_dir_all(&game).unwrap();
            fs::write(base.join("launcher.exe"), []).unwrap();
            if matches!(n, "full" | "later") {
                fs::write(game.join("PetitPlanet.exe"), []).unwrap();
            }
            installs.add(Some(base), (n != "unrelated").then_some(game));
        }
        let launcher = temp.path().join("full/launcher.exe");
        assert_eq!(installs.select(), Some(launcher.clone()));
        let game = temp
            .path()
            .join("full/games/PetitPlanet Game/PetitPlanet.exe");
        assert_eq!(
            resolve(&format!("\"{}\"", game.display())).unwrap(),
            launcher
        );
    }

    #[test]
    fn never_walks_above_the_library_or_executes_arbitrary_files() {
        let temp = tempfile::tempdir().unwrap();
        let game = temp.path().join("library/games/game");
        fs::create_dir_all(&game).unwrap();
        fs::write(temp.path().join("launcher.exe"), []).unwrap();
        assert!(!nearby(&game).any(|p| p.exists()));
        let file = game.join("other.exe");
        fs::write(&file, []).unwrap();
        assert!(resolve(file.to_str().unwrap()).is_err());
    }
}
