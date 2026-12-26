//! The current inland models use 480×288 and include a separate soil class.
//! Keep the patrol grid at 320×192, the classic model's native resolution.
use super::{model::Model, Result};
use image::{GrayImage, Luma};
use imageproc::{distance_transform::Norm, morphology::open};

const SIZE: usize = 480 * 288;
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Version {
    Classic,
    V6,
    #[default]
    V7,
}

impl Version {
    pub(super) fn load(self, root: &std::path::Path) -> Result<Model> {
        let path = root.join("model/inland");
        let load = |file: &str| Model::open(&path.join(file), 480, 288, 2);
        let optional = match self {
            Self::Classic => Some(Model::open(&path.join("inland_seg_v4.onnx"), 320, 192, 2)),
            Self::V6 => Some(load("inland_seg_v6.onnx")),
            Self::V7 => None,
        };
        match optional {
            Some(Ok(model)) => return Ok(model),
            Some(Err(_)) => crate::actions::message::write(
                "MaaPetit_InlandLakeFishing",
                "所选内陆白线模型不可用，改用默认 v7 模型。",
            ),
            None => {}
        }
        load("inland_seg.onnx")
    }
}

/// Every eight input columns cover three output columns. Every five rows
/// cover two output rows. Integer overlap weights reproduce area averaging.
pub(super) fn prepare(view: &[u8], output: &mut [f32]) {
    const X: [&[u16]; 3] = [&[3, 3, 2], &[1, 3, 3, 1], &[2, 3, 3]];
    const Y: [[u16; 3]; 2] = [[2, 2, 1], [1, 2, 2]];
    let pixels = view.as_chunks::<4>().0;
    for y in 0..288 {
        for x in 0..480 {
            let mut sums = [0u16; 3];
            for (dy, wy) in Y[y % 2].into_iter().enumerate() {
                let start = (y * 5 / 2 + dy) * 1280 + x * 8 / 3;
                for (pixel, wx) in pixels[start..].iter().zip(X[x % 3]) {
                    for i in 0..3 {
                        sums[i] += u16::from(pixel[2 - i]) * wx * wy;
                    }
                }
            }
            for (channel, sum) in sums.into_iter().enumerate() {
                output[channel * SIZE + y * 480 + x] =
                    (f32::from(sum) / 40.).round_ties_even() / 255.;
            }
        }
    }
}

pub(super) fn decode<const N: usize>(
    [land, line, water]: &[[f32; N]; 3],
    soil: Option<&[f32; N]>,
) -> Vec<u8> {
    let (w, h) = if soil.is_some() {
        (480, 288)
    } else {
        (320, 192)
    };
    let raw = GrayImage::from_fn(w, h, |x, y| {
        let i = (y * w + x) as usize;
        // P(water) >= 0.5 iff all other relative likelihoods sum to <= 1.
        let wet = water[i] >= land[i]
            && water[i] >= line[i]
            && (land[i] - water[i]).exp()
                + (line[i] - water[i]).exp()
                + soil.map_or(0., |v| (v[i] - water[i]).exp())
                <= 1.;
        Luma([u8::from(wet) * 255])
    });
    let clean = open(&raw, Norm::L1, 1);
    GrayImage::from_fn(320, 192, |x, y| {
        let p = clean.get_pixel((2 * x + 1) * w / 640, (2 * y + 1) * h / 384);
        Luma([u8::from(p[0] > 0)])
    })
    .into_raw()
}

#[test]
fn area_weights_normalize_rgb_and_do_not_bleed_into_adjacent_blocks() {
    let mut view = vec![0u8; 1280 * 720 * 4];
    for y in 0..5 {
        for x in 0..8 {
            view.as_chunks_mut::<4>().0[y * 1280 + x] = [16, 32, 192, 255];
        }
    }
    let mut tensor = vec![0.; SIZE * 3];
    prepare(&view, &mut tensor);
    for (i, sample) in [192., 32., 16.].into_iter().enumerate() {
        assert_eq!(
            &tensor[i * SIZE..i * SIZE + 4],
            &[sample / 255., sample / 255., sample / 255., 0.]
        );
        assert_eq!(tensor[i * SIZE + 482], sample / 255.);
        assert_eq!(tensor[i * SIZE + 960], 0.);
    }
}
