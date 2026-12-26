use petit_flower::npz::Tables;
use std::{env, error::Error, fs, path::Path};

// Preserve the shipped UTF-8 JSON layout, including the space after each comma.
fn names_json(names: &[String]) -> serde_json::Result<Vec<u8>> {
    let mut json = vec![b'['];
    for (i, name) in names.iter().enumerate() {
        if i != 0 {
            json.extend_from_slice(b", ");
        }
        serde_json::to_writer(&mut json, name)?;
    }
    json.push(b']');
    Ok(json)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [source, output] = args.as_slice() else {
        return Err("usage: export_atlas <data directory> <output directory>".into());
    };
    let (tables, _) = Tables::load(Path::new(source))?;
    let output = Path::new(output);
    fs::create_dir_all(output)?;
    fs::write(output.join("names.json"), names_json(&tables.names)?)?;
    fs::write(output.join("icons.bgr"), tables.icons)?;
    fs::write(output.join("digits.raw"), tables.digits)?;
    fs::write(output.join("labels.raw"), tables.labels)?;
    Ok(())
}

#[test]
fn names_keep_unicode_and_escape_json() {
    let json = names_json(&["铃兰".into(), "花\",\n🌹".into()]).unwrap();
    assert_eq!(json, r#"["铃兰", "花\",\n🌹"]"#.as_bytes());
}
