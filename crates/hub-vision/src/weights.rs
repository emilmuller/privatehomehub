use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::Mutex,
};

use candle_core::{Device, Tensor};

use crate::{Result, VisionError};

/// The numbers a model consists of, read from the file its makers published: a zip of uncompressed NumPy arrays.
pub struct Weights {
    file: Mutex<File>,
    arrays: HashMap<String, Array>,
}

struct Array {
    start: u64,
    shape: Vec<usize>,
}

const UNEXPECTED: VisionError = VisionError::Damaged("the model");

impl Weights {
    pub fn open(path: &Path) -> Result<Self> {
        let mut zip = zip::ZipArchive::new(File::open(path)?).map_err(std::io::Error::other)?;
        let mut arrays = HashMap::new();
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).map_err(std::io::Error::other)?;
            let name = entry.name().map_err(std::io::Error::other)?.into_owned();
            let Some(name) = name.strip_prefix("params/").and_then(|name| name.strip_suffix(".npy")) else {
                continue;
            };
            let start = entry.data_start().filter(|_| entry.size() == entry.compressed_size()).ok_or(UNEXPECTED)?;
            let (header, shape) = read_header(&mut entry)?;
            arrays.insert(name.to_owned(), Array { start: start + header, shape });
        }
        Ok(Self { file: Mutex::new(File::open(path)?), arrays })
    }

    fn array(&self, name: &str) -> Result<&Array> {
        self.arrays.get(name).ok_or(UNEXPECTED)
    }

    /// The sizes of an array, such as the number of layers in the first place.
    pub fn shape(&self, name: &str) -> Result<&[usize]> {
        Ok(&self.array(name)?.shape)
    }

    pub fn get(&self, name: &str) -> Result<Tensor> {
        let array = self.array(name)?;
        self.read(array.start, &array.shape)
    }

    /// One entry along the first axis, without reading the others.
    pub fn row(&self, name: &str, row: usize) -> Result<Tensor> {
        let array = self.array(name)?;
        let (rows, shape) = array.shape.split_first().ok_or(UNEXPECTED)?;
        if row >= *rows {
            return Err(UNEXPECTED);
        }
        let len = shape.iter().product::<usize>() * size_of::<f32>();
        self.read(array.start + (row * len) as u64, shape)
    }

    fn read(&self, start: u64, shape: &[usize]) -> Result<Tensor> {
        let mut bytes = vec![0; shape.iter().product::<usize>() * size_of::<f32>()];
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut bytes)?;
        let numbers: Vec<f32> = bytes.as_chunks().0.iter().map(|number| f32::from_le_bytes(*number)).collect();
        Ok(Tensor::from_vec(numbers, shape, &Device::Cpu)?)
    }
}

/// Returns how long the header is and the shape it describes. See the documentation of `numpy.lib.format`.
fn read_header(array: &mut impl Read) -> Result<(u64, Vec<usize>)> {
    let mut start = [0; 10];
    array.read_exact(&mut start)?;
    if !start.starts_with(b"\x93NUMPY\x01") {
        return Err(UNEXPECTED);
    }
    let len = u16::from_le_bytes([start[8], start[9]]);
    let mut header = vec![0; len.into()];
    array.read_exact(&mut header)?;
    let header = String::from_utf8(header).map_err(|_| UNEXPECTED)?;
    if !header.contains("'descr': '<f4'") || !header.contains("'fortran_order': False") {
        return Err(UNEXPECTED);
    }
    let (_, shape) = header.split_once("'shape': (").ok_or(UNEXPECTED)?;
    let (shape, _) = shape.split_once(')').ok_or(UNEXPECTED)?;
    let sizes = shape.split(',').map(str::trim).filter(|size| !size.is_empty());
    let shape = sizes.map(|size| size.parse().map_err(|_| UNEXPECTED)).collect::<Result<_>>()?;
    Ok((start.len() as u64 + u64::from(len), shape))
}
