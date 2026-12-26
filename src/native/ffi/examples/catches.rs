//! Export variable-width training lines or replay a compiled recognizer on
//! stacked Android catch notifications. No game screenshots are persisted.
use anyhow::{Context, Result, bail, ensure};
use petit_hud::{CatchReader, TOAST_WIDTH, catch_bounds, catch_input};
use petit_infer::{Model, Session};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

fn crops(
    path: &Path,
    mut consume: impl FnMut(usize, usize, &[f32]) -> Result<()>,
) -> Result<usize> {
    let mut png = image::ImageReader::open(path)?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(TOAST_WIDTH as u32);
    limits.max_image_height = Some(18 * 90);
    png.limits(limits);
    let sheet = png.decode()?.into_rgb8();
    let (width, height) = (sheet.width() as usize, sheet.height() as usize);
    ensure!(
        matches!(width, 240 | TOAST_WIDTH) && height.is_multiple_of(90),
        "expected 416×90 or 240×90 stacked crops"
    );
    // Match CatchReader.read: pad the legacy width on the right, even
    // when all the columns used by the eventual crop fit in the old band.
    let mut row = vec![0u32; 90 * TOAST_WIDTH];
    let mut line = Vec::new();
    let mut tensor = Vec::new();
    let mut count = 0;
    for (row_index, toast) in sheet.as_raw().chunks_exact(90 * width * 3).enumerate() {
        for (src, dst) in toast
            .chunks_exact(width * 3)
            .zip(row.as_chunks_mut::<TOAST_WIDTH>().0)
        {
            for (&[r, g, b], p) in src.as_chunks::<3>().0.iter().zip(dst) {
                *p = u32::from_le_bytes([b, g, r, 255]);
            }
        }
        let Some(rect) = catch_bounds(&row[44 * TOAST_WIDTH..61 * TOAST_WIDTH]) else {
            continue;
        };
        let [x, y, right, bottom] = rect.map(|v| v as usize);
        if right > width {
            continue;
        }
        line.clear();
        for pixels in row[y * TOAST_WIDTH..bottom * TOAST_WIDTH]
            .as_chunks::<TOAST_WIDTH>()
            .0
        {
            line.extend_from_slice(&pixels[x..right]);
        }
        let w = right - x;
        tensor.resize(3 * 48 * w * 2, 0.);
        ensure!(catch_input(&line, &mut tensor), "invalid toast crop");
        consume(row_index, w, &tensor)?;
        count += 1;
    }
    Ok(count)
}

fn export(files: &[PathBuf]) -> Result<()> {
    let mut output = io::BufWriter::new(io::stdout().lock());
    let mut n = 0;
    for file in files {
        n += crops(file, |_, width, tensor| {
            output.write_all(&(width as u32 * 2).to_le_bytes())?;
            for value in tensor {
                output.write_all(&value.to_le_bytes())?;
            }
            Ok(())
        })
        .with_context(|| file.display().to_string())?;
    }
    ensure!(n > 0, "no text lines found");
    output.flush()?;
    eprintln!("{n} lines from {} sheets", files.len());
    Ok(())
}

fn read(files: &[PathBuf], plan: &Path, names: Option<&Path>, keys: &Path) -> Result<()> {
    let keys = fs::read_to_string(keys)?;
    let mut reader = match names {
        Some(path) => CatchReader::new(&fs::read_to_string(path)?, &keys),
        None => petit_game::catch_reader(&keys),
    }
    .context("invalid catalog or keys")?;
    let model = Model::load(&fs::read(plan)?)?;
    ensure!(
        model.is_text_line() && model.output_shape().last() == Some(&reader.classes()),
        "expected a matching text recognizer"
    );
    let mut session = Session::new(model);
    for path in files {
        reader.reset();
        // Sheet rows 1..=8 are the reel ring. The remaining rows are
        // sequential samples after release. Keep voting to catch late conflicts.
        let mut first_confirmation = None;
        let mut settled = None;
        let n = crops(path, |row, width, data| {
            session.set_text_width(width * 2)?;
            session.input_mut().copy_from_slice(data);
            reader.vote(session.run(), width);
            if reader.result().is_some() {
                first_confirmation.get_or_insert(row + 1);
            }
            if let Some(name) = reader.settled() {
                settled.get_or_insert((row + 1, name.to_str()?.to_owned()));
            }
            Ok(())
        })
        .with_context(|| path.display().to_string())?;
        let name = reader.result().map(|s| s.to_str()).transpose()?;
        println!(
            "{}",
            serde_json::json!({
                "file": path.file_name().unwrap().to_string_lossy(),
                "crops": n,
                "confirmed_row": first_confirmation,
                "settled": settled,
                "name": name
            })
        );
    }
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [mode, folder, rest @ ..] = args.as_slice() else {
        bail!("expected export DIR or read DIR PLAN [NAMES] KEYS")
    };
    let mut files = fs::read_dir(folder)?
        .map(|p| p.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    files.retain(|p| {
        p.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
            && !p
                .file_stem()
                .is_some_and(|f| f.to_string_lossy().ends_with(".frame"))
    });
    files.sort();
    ensure!(!files.is_empty(), "no notification sheets");
    match (mode.to_str(), rest) {
        (Some("export"), []) => export(&files),
        (Some("read"), [plan, keys]) => read(&files, plan, None, keys),
        (Some("read"), [plan, names, keys]) => read(&files, plan, Some(names), keys),
        _ => bail!("expected export DIR or read DIR PLAN [NAMES] KEYS"),
    }
}
