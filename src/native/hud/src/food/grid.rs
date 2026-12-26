use super::FoodView;

#[derive(Clone, Debug)]
pub struct FoodSlot {
    pub center: [usize; 2],
    pub buff: bool,
    pub perfect: bool,
    pub disabled: bool,
    icon: [[u8; 3]; 36],
}

impl FoodSlot {
    /// Compare the central icon, not the color of its plate or a new
    /// selection badge. Rows can shift a couple of pixels on a curved grid.
    pub fn difference(&self, other: &Self) -> u32 {
        let mut sum = 0;
        for (a, b) in self.icon.iter().zip(&other.icon) {
            for (&x, &y) in a.iter().zip(b) {
                sum += u32::from(x.abs_diff(y));
            }
        }
        sum / (self.icon.len() * 3) as u32
    }
}

#[derive(Debug)]
pub struct FoodGrid(pub Vec<FoodSlot>);

impl FoodGrid {
    pub fn overlap(&self, next: &Self) -> Option<usize> {
        // Only accept a unique suffix/prefix alignment of whole rows.
        // Never count a matching single color as proof of scrolling.
        let mut matches = (0..self.0.len()).step_by(4).filter_map(|start| {
            let old = &self.0[start..];
            if old.len() > next.0.len() {
                return None;
            }
            let mut total = 0;
            for (a, b) in old.iter().zip(&next.0) {
                let diff = a.difference(b);
                if diff > 49 {
                    return None;
                }
                total += diff;
            }
            (total <= old.len() as u32 * 20).then_some(old.len())
        });
        let result = matches.next()?;
        matches.next().is_none().then_some(result)
    }

    pub fn still(&self, next: &Self) -> bool {
        self.0.len() == next.0.len()
            && self
                .0
                .iter()
                .zip(&next.0)
                .all(|(a, b)| a.center[1].abs_diff(b.center[1]) <= 1 && a.difference(b) <= 18)
    }
}

const PLATES: [[u8; 3]; 5] = [
    [211, 167, 60],
    [158, 133, 166],
    [130, 181, 186],
    [203, 203, 199],
    [209, 216, 200],
];
fn near(pixel: [u8; 3], color: [u8; 3]) -> bool {
    pixel.iter().zip(color).all(|(&p, c)| p.abs_diff(c) <= 6)
}

fn plate(pixel: [u8; 3]) -> bool {
    PLATES.iter().any(|&c| near(pixel, c))
}

// The four columns follow the bowed edge of the inventory panel.
// Determine the vertical offset from complete plates, including ones
// later in the list in case an icon cuts the top plate in two.
fn origin(y: usize) -> usize {
    let y = y as f32;
    (948. + 0.00045 * (277. - y).max(0.).powi(2) + 0.00031 * (y - 330.).max(0.).powi(2)).round()
        as usize
}

impl FoodView<'_> {
    pub fn selected(self, slot: &FoodSlot) -> bool {
        let [x, y] = slot.center;
        self.count([x + 1, y - 31, x + 26, y - 9], |[r, g, b]| {
            r > 225 && (102..159).contains(&g) && b < 106
        }) > 94
    }

    fn slot(self, x: usize, y: usize) -> Option<FoodSlot> {
        let rect = [x - 26, y - 26, x + 27, y + 27];
        if self.count(rect, plate) < 100 {
            return None;
        }
        let disabled = self.count(rect, |p| near(p, PLATES[4])) > 150;
        let buff = self.count([x - 26, y - 26, x - 8, y - 8], |[r, g, b]| {
            (120..201).contains(&g) && r < 186 && b < 110 && g > r
        }) > 80;
        let perfect = self.count([x - 26, y + 9, x - 7, y + 26], |[r, g, b]| {
            r > 247 && g >= 238 && (175..226).contains(&b)
        }) > 70;
        let icon = std::array::from_fn(|i| {
            let (l, t) = (x - 15 + (i % 6) * 5, y - 15 + (i / 6) * 5);
            let mut sum = [0u32; 3];
            for p in self.pixels([l, t, l + 5, t + 5]) {
                for (s, c) in sum.iter_mut().zip(p) {
                    *s += u32::from(c)
                }
            }
            sum.map(|v| (v / 25) as u8)
        });
        Some(FoodSlot {
            center: [x, y],
            buff,
            perfect,
            disabled,
            icon,
        })
    }

    pub fn grid(self) -> Option<FoodGrid> {
        let mut anchors = Vec::new();
        for b in self.blobs([909, 53, 1189, 502], plate) {
            if !(47..=56).contains(&b.width) || !(46..=56).contains(&b.height) {
                continue;
            }
            let y = b.y + b.height / 2;
            let x = b.x + b.width / 2;
            let col = (x + 32).saturating_sub(origin(y)) / 64;
            if col >= 4 || x.abs_diff(origin(y) + 64 * col) > 6 {
                continue;
            }
            let head = y - if y < 211 { (col * 5 + 1) / 3 } else { col };
            anchors.push(head);
        }
        anchors.sort_unstable();
        let first = *anchors.first()?;
        let mut slots = Vec::new();
        let mut gap = false;
        let mut row = first;
        while row <= 477 {
            let begin = anchors.partition_point(|&v| v + 8 < row);
            let end = anchors.partition_point(|&v| v <= row + 8);
            let y = if end > begin {
                anchors[(begin + end) / 2]
            } else {
                row
            };
            for col in 0..4 {
                let x = origin(y) + 64 * col;
                let cy = y + if y < 211 { (col * 5 + 1) / 3 } else { col };
                if let Some(item) = self.slot(x, cy) {
                    if gap {
                        return None;
                    }
                    slots.push(item);
                } else {
                    gap = true;
                }
            }
            row = y + 63;
        }
        (!slots.is_empty()).then_some(FoodGrid(slots))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(values: &[u8]) -> FoodGrid {
        FoodGrid(
            values
                .iter()
                .flat_map(|&v| {
                    (0..4).map(move |i| FoodSlot {
                        center: [960 + 64 * i, 90],
                        buff: false,
                        perfect: false,
                        disabled: false,
                        icon: [[v; 3]; 36],
                    })
                })
                .collect(),
        )
    }

    #[test]
    fn scroll_overlap_requires_one_unambiguous_row_boundary() {
        let old = rows(&[10, 80, 140]);
        assert_eq!(old.overlap(&rows(&[85, 143, 210])), Some(8));
        assert_eq!(old.overlap(&rows(&[15, 32, 40])), None);
        assert_eq!(rows(&[10, 10]).overlap(&rows(&[10, 10, 180])), None);
    }
}
