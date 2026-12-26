use super::FoodView;
use crate::TextLine;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Serving {
    pub coin: [usize; 2],
    pub center: [usize; 2],
    pub checked: bool,
}

impl Serving {
    pub fn price<'a>(&self, view: FoodView<'a>) -> Option<TextLine<'a>> {
        let [x, y] = self.coin;
        view.line([x + 9, y - 11, self.center[0] + 36, y + 12])
    }
}

impl FoodView<'_> {
    pub fn servings(self) -> Vec<Vec<Serving>> {
        let gold = |[r, g, b]: [u8; 3]| {
            r.saturating_sub(b) > 63 && r > 168 && (123..221).contains(&g) && b > 37
        };
        let mut coins = self
            .blobs([340, 165, 950, 385], gold)
            .into_iter()
            .filter_map(|bbox| {
                if !(14..=18).contains(&bbox.width) || !(14..=18).contains(&bbox.height) {
                    return None;
                }
                let x = bbox.x + bbox.width / 2;
                let y = bbox.y + bbox.height / 2;
                // Citrus slices inside the drink icon have a coin-sized gold
                // outline, but the interior is much paler than a price coin.
                if y < 183 || self.count([x - 8, y - 8, x + 8, y + 8], gold) < 162 {
                    return None;
                }
                let col = (x + 42 - 375) / 84;
                let cx = 387 + (col * 842 + 5) / 10;
                if col >= 7 || !(3..=28).contains(&cx.saturating_sub(x)) {
                    return None;
                }
                // The lower rim survives even when the checkmark just
                // above the icon is clipped by the top of the scroll area.
                let rim = self.count([cx - 21, y - 28, cx + 21, y - 10], |[r, g, b]| {
                    r > 241 && g > 242 && b > 200
                });
                let checked = match rim {
                    0..=46 => false,
                    135.. => true,
                    _ => return None,
                };
                Some(Serving {
                    coin: [x, y],
                    center: [cx, y.saturating_sub(45).max(166)],
                    checked,
                })
            })
            .collect::<Vec<_>>();
        coins.sort_by_key(|cell| cell.coin[1]);
        let mut rows = Vec::new();
        for group in coins.chunk_by(|a, b| a.coin[1].abs_diff(b.coin[1]) < 4) {
            let mut row = group.to_vec();
            row.sort_by_key(|cell| cell.center[0]);
            if row
                .iter()
                .enumerate()
                .all(|(i, cell)| cell.center[0].abs_diff(387 + i * 84) < 3)
            {
                rows.push(row);
            }
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_lower_rim_tracks_a_serving_even_with_the_top_clipped() {
        let mut img = vec![0xffe5e4cd; 1280 * 576];
        for x in [370, 454] {
            for y in 199..215 {
                img[y * 1280 + x - 8..y * 1280 + x + 8].fill(0xffdcaf4c);
            }
        }
        for y in 182..188 {
            img[y * 1280 + 367..y * 1280 + 407].fill(0xfffffee1);
        }
        let rows = FoodView::new(&img).unwrap().servings();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].iter().map(|cell| cell.checked).collect::<Vec<_>>(),
            [true, false]
        );
    }
}
