use super::{super::color_template::Template, grid};
use std::path::Path;
const ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../../");
fn warning() -> Template {
    Template::load(&Path::new(ROOT).join("resource/image/glenn_sell_undonated_warn.png")).unwrap()
}
pub(super) fn fixture(i: usize) -> Vec<u8> {
    let name = [
        "0_main",
        "1_blackband_3star",
        "2_undonated_1star",
        "3_qty14_1star",
    ][i];
    let mut data = image::open(
        Path::new(ROOT).join(format!("tests/fixtures/glenn_sell/glenn_sell_{name}.png")),
    )
    .unwrap()
    .into_rgb8()
    .into_raw();
    for p in data.as_chunks_mut::<3>().0 {
        p.swap(0, 2);
    }
    data
}

#[test]
fn identify_grid_and_preserve_existing_selection() {
    let warning = warning();
    for (i, selected) in [vec![], vec![11], vec![6, 11], vec![6, 11, 21]]
        .into_iter()
        .enumerate()
    {
        let data = fixture(i);
        let pixels = data.as_chunks::<3>().0;
        let rows = grid::rows(pixels);
        assert_eq!(rows.len(), 8, "{rows:?}");
        assert!(rows.iter().all(|r| r.len() == 4), "{rows:?}");
        let tiles = rows.into_iter().flatten().collect::<Vec<_>>();
        let actual = tiles
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.selected(pixels).then_some(i))
            .collect::<Vec<_>>();
        assert_eq!(actual, selected);
        assert_eq!(grid::bubble(pixels), i > 0);
        let warnings = tiles
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.warning(pixels, &warning).then_some(i))
            .collect::<Vec<_>>();
        match i {
            0 => assert_eq!(warnings, [5, 6, 12, 18]),
            2 => assert_eq!(warnings, [0, 6]),
            _ => {}
        }
    }
}
