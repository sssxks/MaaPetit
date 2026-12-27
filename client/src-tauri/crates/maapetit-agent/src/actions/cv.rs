//! The bundled Maa OpenCV exposes the stable C API. Keep its library alive for
//! every call and use only contiguous, Rust-owned inputs and outputs.
use std::{ffi::c_void, mem::MaybeUninit, path::PathBuf};
use winsafe::{guard::FreeLibraryGuard, HINSTANCE};

#[repr(C)]
struct Mat {
    kind: i32,
    step: i32,
    refs: *mut i32,
    header_refs: i32,
    data: *mut c_void,
    rows: i32,
    cols: i32,
}
type Init = unsafe extern "C" fn(*mut Mat, i32, i32, i32, *mut c_void, i32) -> *mut Mat;
type Resize = unsafe extern "C" fn(*const Mat, *mut Mat, i32);
type Match = unsafe extern "C" fn(*const Mat, *const Mat, *mut Mat, i32);
type Color = unsafe extern "C" fn(*const Mat, *mut Mat, i32);

pub(super) struct Cv {
    _library: FreeLibraryGuard,
    init: Init,
    resize: Resize,
    correlate: Match,
    color: Color,
}

pub(super) const CUBIC: i32 = 2;
pub(super) const AREA: i32 = 3;
pub(super) const LINEAR: i32 = 1;
pub(super) const NEAREST: i32 = 0;

impl Cv {
    pub fn load() -> Option<Self> {
        let dir = std::env::var_os("MAAFW_BINARY_PATH")
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| Some(std::env::current_exe().ok()?.with_file_name("maafw")))?;
        let path = dir.join("opencv_world4_maa.dll").canonicalize().ok()?;
        let library = HINSTANCE::LoadLibrary(path.to_str()?).ok()?;
        // SAFETY: signatures are OpenCV 4 core_c.h and imgproc_c.h, cdecl.
        // These pointers never outlive the owning FreeLibraryGuard.
        unsafe {
            Some(Self {
                init: std::mem::transmute::<*const c_void, Init>(
                    library.GetProcAddress("cvInitMatHeader").ok()?,
                ),
                resize: std::mem::transmute::<*const c_void, Resize>(
                    library.GetProcAddress("cvResize").ok()?,
                ),
                correlate: std::mem::transmute::<*const c_void, Match>(
                    library.GetProcAddress("cvMatchTemplate").ok()?,
                ),
                color: std::mem::transmute::<*const c_void, Color>(
                    library.GetProcAddress("cvCvtColor").ok()?,
                ),
                _library: library,
            })
        }
    }

    // Private headers never escape the synchronous call below. Shared slice
    // headers are passed only as const inputs. Outputs are fresh allocations.
    fn header<T>(&self, data: *mut T, len: usize, w: usize, channels: usize, depth: i32) -> Mat {
        assert!((1..=4096).contains(&w) && matches!(channels, 1 | 3));
        let h = len / (w * channels);
        assert!((1..=4096).contains(&h) && len == w * h * channels);
        let mut m = MaybeUninit::zeroed();
        // SAFETY: the legacy initializer writes a complete header (no pixel
        // accesses). CV_AUTOSTEP computes a packed stride for this type.
        unsafe {
            (self.init)(
                m.as_mut_ptr(),
                h as i32,
                w as i32,
                depth + 8 * (channels as i32 - 1),
                data.cast(),
                i32::MAX,
            );
            m.assume_init()
        }
    }

    pub fn resize(
        &self,
        data: &[u8],
        width: usize,
        channels: usize,
        (w, h): (usize, usize),
        method: i32,
    ) -> Vec<u8> {
        let src = self.header(data.as_ptr().cast_mut(), data.len(), width, channels, 0);
        let mut out = vec![0; w * h * channels];
        let mut dst = self.header(out.as_mut_ptr(), out.len(), w, channels, 0);
        // SAFETY: packed CV_8U matrices with identical channel counts.
        unsafe { (self.resize)(&src, &mut dst, method) };
        out
    }
    pub fn gray(&self, data: &[u8], width: usize) -> Vec<u8> {
        let src = self.header(data.as_ptr().cast_mut(), data.len(), width, 3, 0);
        let mut out = vec![0; data.len() / 3];
        let mut dst = self.header(out.as_mut_ptr(), out.len(), width, 1, 0);
        // SAFETY: CV_BGR2GRAY reads three channels and writes one.
        unsafe { (self.color)(&src, &mut dst, 6) };
        out
    }
    fn scores(&self, src: Mat, tpl: Mat, method: i32) -> Vec<f32> {
        assert!(src.cols >= tpl.cols && src.rows >= tpl.rows);
        let w = (src.cols - tpl.cols + 1) as usize;
        let mut out = vec![0f32; w * (src.rows - tpl.rows + 1) as usize];
        let mut dst = self.header(out.as_mut_ptr(), out.len(), w, 1, 5);
        // SAFETY: equal input formats, valid template dimensions and an
        // exclusive CV_32FC1 output of the exact correlation map size.
        unsafe { (self.correlate)(&src, &tpl, &mut dst, method) };
        out
    }
    pub fn ccorr(&self, src: &[f32], w: usize, tpl: &[f32], tw: usize, c: usize) -> Vec<f32> {
        self.scores(
            self.header(src.as_ptr().cast_mut(), src.len(), w, c, 5),
            self.header(tpl.as_ptr().cast_mut(), tpl.len(), tw, c, 5),
            2,
        )
    }

    pub fn gray_coeff(&self, src: &[u8], w: usize, tpl: &[u8], tw: usize) -> Vec<f32> {
        self.scores(
            self.header(src.as_ptr().cast_mut(), src.len(), w, 1, 0),
            self.header(tpl.as_ptr().cast_mut(), tpl.len(), tw, 1, 0),
            5,
        )
    }

    pub fn edges(&self, gray: &[u8], width: usize) -> Option<Vec<u8>> {
        type Canny = unsafe extern "C" fn(*const Mat, *mut Mat, f64, f64, i32);
        let src = self.header(gray.as_ptr().cast_mut(), gray.len(), width, 1, 0);
        let mut out = vec![0u8; gray.len()];
        let mut dst = self.header(out.as_mut_ptr(), out.len(), width, 1, 0);
        // SAFETY: imgproc_c.h cvCanny on disjoint, equally sized CV_8UC1 matrices.
        unsafe {
            let canny = std::mem::transmute::<*const c_void, Canny>(
                self._library.GetProcAddress("cvCanny").ok()?,
            );
            canny(&src, &mut dst, 50., 100., 3);
        }
        Some(out)
    }

    pub fn line_mask(
        &self,
        size: (usize, usize),
        start: (i32, i32),
        end: (i32, i32),
        thickness: i32,
    ) -> Option<Vec<u8>> {
        #[repr(C)]
        struct Point(i32, i32);
        #[repr(C)]
        struct Scalar([f64; 4]);
        type Line = unsafe extern "C" fn(*mut Mat, Point, Point, Scalar, i32, i32, i32);
        assert!((1..=4096).contains(&size.0) && (1..=4096).contains(&size.1));
        assert!((1..=256).contains(&thickness));
        let mut out = vec![0u8; size.0 * size.1];
        let mut dst = self.header(out.as_mut_ptr(), out.len(), size.0, 1, 0);
        // SAFETY: cvLine takes CvPoint and CvScalar by value and clips to
        // the writable CV_8UC1 destination. The DLL remains borrowed throughout.
        unsafe {
            let line = std::mem::transmute::<*const c_void, Line>(
                self._library.GetProcAddress("cvLine").ok()?,
            );
            line(
                &mut dst,
                Point(start.0, start.1),
                Point(end.0, end.1),
                Scalar([1.; 4]),
                thickness,
                8,
                0,
            );
        }
        Some(out)
    }
    pub fn best(
        &self,
        src: &[u8],
        w: usize,
        tpl: &[u8],
        tw: usize,
        c: usize,
    ) -> (f64, usize, usize) {
        let scores = self.scores(
            self.header(src.as_ptr().cast_mut(), src.len(), w, c, 0),
            self.header(tpl.as_ptr().cast_mut(), tpl.len(), tw, c, 0),
            5,
        );
        peak(scores, w - tw + 1)
    }
}

pub(super) fn peak(scores: Vec<f32>, width: usize) -> (f64, usize, usize) {
    let mut best = (-1., 0, 0);
    for (i, v) in scores.into_iter().enumerate() {
        if v.is_finite() && f64::from(v) > best.0 {
            best = (v.into(), i % width, i / width);
        }
    }
    best
}

impl Cv {
    pub fn ellipse(
        &self,
        mask: &[u8],
        w: usize,
        radius: i32,
        iterations: i32,
        erode: bool,
    ) -> Option<Vec<u8>> {
        type Make = unsafe extern "C" fn(i32, i32, i32, i32, i32, *const i32) -> *mut c_void;
        type Apply = unsafe extern "C" fn(*const Mat, *mut Mat, *mut c_void, i32);
        type Free = unsafe extern "C" fn(*mut *mut c_void);
        assert!((1..=64).contains(&radius) && (1..=16).contains(&iterations));
        let src = self.header(mask.as_ptr().cast_mut(), mask.len(), w, 1, 0);
        let mut out = vec![0u8; mask.len()];
        let mut dst = self.header(out.as_mut_ptr(), out.len(), w, 1, 0);
        // SAFETY: imgproc_c.h, matching CV_8UC1 buffers and a centred CV_SHAPE_ELLIPSE.
        // Resolve every symbol before allocating the owned kernel.
        unsafe {
            let make = std::mem::transmute::<*const c_void, Make>(
                self._library
                    .GetProcAddress("cvCreateStructuringElementEx")
                    .ok()?,
            );
            let apply = std::mem::transmute::<*const c_void, Apply>(
                self._library
                    .GetProcAddress(if erode { "cvErode" } else { "cvDilate" })
                    .ok()?,
            );
            let free = std::mem::transmute::<*const c_void, Free>(
                self._library
                    .GetProcAddress("cvReleaseStructuringElement")
                    .ok()?,
            );
            let s = radius * 2 + 1;
            let mut k = make(s, s, radius, radius, 2, std::ptr::null());
            if k.is_null() {
                return None;
            }
            apply(&src, &mut dst, k, iterations);
            free(&mut k);
        }
        Some(out)
    }
    pub fn distance(&self, mask: &[u8], w: usize) -> Option<Vec<f32>> {
        type Distance =
            unsafe extern "C" fn(*const Mat, *mut Mat, i32, i32, *const f32, *mut Mat, i32);
        let src = self.header(mask.as_ptr().cast_mut(), mask.len(), w, 1, 0);
        let mut out = vec![0f32; mask.len()];
        let mut dst = self.header(out.as_mut_ptr(), out.len(), w, 1, 5);
        // SAFETY: cvDistTransform, CV_DIST_L2 with 5x5 mask, no label output.
        unsafe {
            let transform = std::mem::transmute::<*const c_void, Distance>(
                self._library.GetProcAddress("cvDistTransform").ok()?,
            );
            transform(
                &src,
                &mut dst,
                2,
                5,
                std::ptr::null(),
                std::ptr::null_mut(),
                0,
            );
        }
        Some(out)
    }
    pub fn contours(&self, mask: &[u8], w: usize) -> Option<Vec<Vec<[i32; 2]>>> {
        #[repr(C)]
        struct Seq {
            flags: i32,
            header_size: i32,
            prev: *const Seq,
            next: *const Seq,
            parent: *const Seq,
            child: *const Seq,
            total: i32,
            elem_size: i32,
        }
        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Pair(i32, i32);
        type New = unsafe extern "C" fn(i32) -> *mut c_void;
        type Free = unsafe extern "C" fn(*mut *mut c_void);
        type Find = unsafe extern "C" fn(
            *mut Mat,
            *mut c_void,
            *mut *const Seq,
            i32,
            i32,
            i32,
            Pair,
        ) -> i32;
        type CopyPoints = unsafe extern "C" fn(*const Seq, *mut [i32; 2], Pair) -> *mut c_void;
        // cvFindContours clears the outermost row/column. Supply the same
        // one-pixel border and negative offset as the OpenCV C++ wrapper.
        let h = mask.len() / w;
        let mut padded = vec![0u8; (w + 2) * (h + 2)];
        for (row, src) in padded
            .chunks_exact_mut(w + 2)
            .skip(1)
            .zip(mask.chunks_exact(w))
        {
            row[1..=w].copy_from_slice(src)
        }
        let mut src = self.header(padded.as_mut_ptr(), padded.len(), w + 2, 1, 0);
        let mut result = vec![];
        // SAFETY: core_c.h and imgproc_c.h. Seq represents the stable prefix
        // of CvSeq. Storage owns all links until release. The oversized header
        // accommodates CvContour. CHAIN_APPROX_NONE emits CvPoint (two ints).
        unsafe {
            let new = std::mem::transmute::<*const c_void, New>(
                self._library.GetProcAddress("cvCreateMemStorage").ok()?,
            );
            let free = std::mem::transmute::<*const c_void, Free>(
                self._library.GetProcAddress("cvReleaseMemStorage").ok()?,
            );
            let find = std::mem::transmute::<*const c_void, Find>(
                self._library.GetProcAddress("cvFindContours").ok()?,
            );
            let copy = std::mem::transmute::<*const c_void, CopyPoints>(
                self._library.GetProcAddress("cvCvtSeqToArray").ok()?,
            );
            let mut mem = new(0);
            if mem.is_null() {
                return None;
            }
            let mut head = std::ptr::null();
            find(&mut src, mem, &mut head, 160, 1, 1, Pair(-1, -1));
            while let Some(seq) = head.as_ref() {
                if seq.elem_size == 8 && seq.total > 0 {
                    let mut pts = vec![[0, 0]; seq.total as usize];
                    copy(head, pts.as_mut_ptr(), Pair(0, seq.total));
                    result.push(pts);
                }
                head = seq.next;
            }
            free(&mut mem);
        }
        Some(result)
    }
}
