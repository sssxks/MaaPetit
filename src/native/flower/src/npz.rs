//! Host-side access to the two flower archives. Android consumes raw arrays.
use npyz::{DType, NpyFile, Order, TypeChar};
use std::{
    fs::File,
    io::{BufReader, Read},
    path::Path,
};
use zip::ZipArchive;

type Result<T> = std::result::Result<T, String>;

pub struct Tables {
    pub names: Vec<String>,
    pub icons: Vec<u8>,
    pub digits: Vec<u8>,
    pub labels: Vec<u8>,
}

pub struct Archive(ZipArchive<File>);

impl Archive {
    fn open(path: &Path) -> Result<Self> {
        let file =
            File::open(path).map_err(|e| format!("无法打开花卉资源 {}：{e}", path.display()))?;
        Ok(Self(
            ZipArchive::new(file).map_err(|e| format!("花卉资源损坏：{e}"))?,
        ))
    }

    fn array(&mut self, name: &str, shape: &[usize]) -> Result<(npyz::NpyHeader, Vec<u8>)> {
        let entry = self
            .0
            .by_name(&format!("{name}.npy"))
            .map_err(|e| format!("缺少花卉资源 {name}：{e}"))?;
        let mut reader = BufReader::new(entry);
        let header =
            npyz::NpyHeader::from_reader(&mut reader).map_err(|e| format!("{name}: {e}"))?;
        // Only the length of the 1-D names and labels tables is variable.
        if header.shape().len() != shape.len()
            || header
                .shape()
                .iter()
                .zip(shape)
                .any(|(&got, &expected)| got == 0 || (expected != 0 && got != expected as u64))
        {
            return Err(format!("花卉资源 {name} 尺寸不符。"));
        }
        let size = header
            .shape()
            .iter()
            .try_fold(header.dtype().num_bytes().unwrap_or(0), |n, &d| {
                n.checked_mul(usize::try_from(d).ok()?)
            });
        let mut bytes = Vec::new();
        reader
            .read_to_end(&mut bytes)
            .map_err(|e| format!("无法读取 {name}：{e}"))?;
        if size != Some(bytes.len()) {
            return Err(format!("花卉资源 {name} 数据长度不符。"));
        }
        Ok((header, bytes))
    }

    pub fn pixels(&mut self, name: &str, shape: &[usize]) -> Result<Vec<u8>> {
        let (header, bytes) = self.array(name, shape)?;
        // npyz validates the dtype. No scalar decoding is needed for raw u8.
        let order = header.order();
        NpyFile::with_header(header, bytes.as_slice())
            .data::<u8>()
            .map_err(|e| format!("{name}: {e}"))?;
        if order == Order::Fortran {
            // ndarray.tofile always writes in C order.
            let mut result = vec![0; bytes.len()];
            for (mut index, byte) in result.iter_mut().enumerate() {
                let mut source = 0;
                for &dim in shape.iter().rev() {
                    source = source * dim + index % dim;
                    index /= dim;
                }
                *byte = bytes[source];
            }
            return Ok(result);
        }
        Ok(bytes)
    }
}

fn labels(array: NpyFile<&[u8]>) -> Result<Vec<u8>> {
    let error = "花卡数量标签无效。";
    let DType::Plain(t) = array.dtype() else {
        return Err(error.into());
    };
    // NumPy producers can use different widths and byte orders. Convert only
    // exact digits, before narrowing can turn 256 or a fraction into a label.
    fn decode<T: npyz::Deserialize>(
        array: NpyFile<&[u8]>,
        number: impl Fn(T) -> f64,
    ) -> Result<Vec<u8>> {
        array
            .data::<T>()
            .map_err(|e| e.to_string())?
            .map(|v| {
                let value = number(v.map_err(|e| e.to_string())?);
                let digit = value as u8;
                if f64::from(digit) != value {
                    return Err(format!("花卡数量标签无效：{value}"));
                }
                Ok(digit)
            })
            .collect()
    }
    match (t.type_char(), t.size_field()) {
        (TypeChar::Int, 1) => decode::<i8>(array, f64::from),
        (TypeChar::Int, 2) => decode::<i16>(array, f64::from),
        (TypeChar::Int, 4) => decode::<i32>(array, f64::from),
        (TypeChar::Int, 8) => decode::<i64>(array, |v| v as f64),
        (TypeChar::Uint, 1) => decode::<u8>(array, f64::from),
        (TypeChar::Uint, 2) => decode::<u16>(array, f64::from),
        (TypeChar::Uint, 4) => decode::<u32>(array, f64::from),
        (TypeChar::Uint, 8) => decode::<u64>(array, |v| v as f64),
        (TypeChar::Float, 2) => decode::<npyz::half::f16>(array, f64::from),
        (TypeChar::Float, 4) => decode::<f32>(array, f64::from),
        (TypeChar::Float, 8) => decode::<f64>(array, std::convert::identity),
        _ => Err(error.into()),
    }
}

impl Tables {
    /// Keep the UI archive open for desktop-only button templates.
    pub fn load(dir: &Path) -> Result<(Self, Archive)> {
        let mut inventory = Archive::open(&dir.join("flower_inventory.npz"))?;
        let (header, data) = inventory.array("names", &[0])?;
        let names = NpyFile::with_header(header, data.as_slice())
            .into_vec::<String>()
            .map_err(|e| format!("names: {e}"))?;
        let icons = inventory.pixels("icons", &[2 * names.len(), 32, 32, 3])?;
        let mut ui = Archive::open(&dir.join("flower_ui.npz"))?;
        let (header, data) = ui.array("labels", &[0])?;
        let labels = labels(NpyFile::with_header(header, data.as_slice()))?;
        let digits = ui.pixels("digits", &[labels.len(), 12, 8])?;
        crate::digits::validate(&digits, &labels)?;
        Ok((
            Self {
                names,
                icons,
                digits,
                labels,
            },
            ui,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packaged_tables_fit_both_consumers() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../resource/data");
        let (tables, mut ui) = Tables::load(&dir).unwrap();
        let atlas = crate::Atlas::new(&tables.icons).unwrap();
        assert_eq!(atlas.icon_count(), tables.names.len() * 2);
        crate::Digits::new(&tables.digits, &tables.labels).unwrap();
        assert!(ui.pixels("plant", &[45, 24]).is_err());
        assert!(ui.pixels("missing", &[1]).is_err());
    }

    #[test]
    fn narrowing_never_creates_valid_labels() {
        use npyz::WriterBuilder;
        fn decode(values: &[f64]) -> Result<Vec<u8>> {
            let mut bytes = Vec::new();
            let mut writer = npyz::WriteOptions::new()
                .default_dtype()
                .shape(&[values.len() as u64])
                .writer(&mut bytes)
                .begin_nd()
                .unwrap();
            writer.extend(values.iter().copied()).unwrap();
            writer.finish().unwrap();
            labels(NpyFile::new(bytes.as_slice()).unwrap())
        }
        assert_eq!(decode(&[9., 0., 9.]).unwrap(), [9, 0, 9]);
        for bad in [-1., 0.5, 256., f64::NAN] {
            assert!(decode(&[bad]).is_err());
        }
    }

    #[test]
    fn duplicate_samples_cannot_replace_a_digit_or_hide_an_extra_label() {
        let samples = [0; 11 * 12 * 8];
        let mut values = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 3];
        assert!(crate::digits::validate(&samples, &values).is_ok());
        values[10] = 10;
        assert!(crate::digits::validate(&samples, &values).is_err());
        values[10] = 3;
        values[9] = 8;
        assert!(crate::digits::validate(&samples, &values).is_err());
    }
}
