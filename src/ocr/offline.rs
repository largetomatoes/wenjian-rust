use super::{Glyph, Line, MAX_GLYPHS, MAX_LINES, OcrPage, PageRect, Result, finish, trace};
use libc::{c_char, c_int, c_uchar, c_void};
use objc2_core_graphics::{CGBitmapContextGetBytesPerRow, CGBitmapContextGetData, CGContext};
use std::ffi::{CStr, CString};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::{NonNull, null_mut};

const OEM_LSTM_ONLY: c_int = 1;
const PSM_AUTO: c_int = 3;
const RIL_TEXTLINE: c_int = 2;
const RIL_WORD: c_int = 3;
const RIL_SYMBOL: c_int = 4;

pub(super) fn bundle_paths() -> Result<(PathBuf, PathBuf)> {
    let executable = std::env::current_exe()?;
    let contents = executable
        .parent()
        .and_then(|path| path.parent())
        .ok_or("没有找到应用资源。")?;
    Ok((
        contents.join("Frameworks").join("libwenjian-ocr.dylib"),
        contents
            .join("Resources")
            .join("offline-ocr")
            .join("models"),
    ))
}

struct Library(NonNull<c_void>);

impl Library {
    fn open(path: &CStr) -> Result<Self> {
        let handle = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        NonNull::new(handle)
            .map(Self)
            .ok_or_else(|| "无法打开随应用提供的离线识别引擎。".into())
    }

    fn symbol(&self, name: &CStr) -> Result<NonNull<c_void>> {
        NonNull::new(unsafe { libc::dlsym(self.0.as_ptr(), name.as_ptr()) })
            .ok_or_else(|| format!("离线识别引擎缺少接口 {}。", name.to_string_lossy()).into())
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        unsafe { libc::dlclose(self.0.as_ptr()) };
    }
}

// The pointed-to objects are owned by Tesseract. Each handle is dropped before the library.
struct Object(NonNull<c_void>, unsafe extern "C" fn(*mut c_void));

impl Object {
    fn ptr(&self) -> *mut c_void {
        self.0.as_ptr()
    }
}

impl Drop for Object {
    fn drop(&mut self) {
        unsafe { (self.1)(self.ptr()) };
    }
}

#[derive(Default)]
struct TextLine {
    text: String,
    spans: Vec<Glyph>,
    bounds: Option<PageRect>,
}

impl TextLine {
    fn push(&mut self, symbol: &str, word_start: bool, bounds: PageRect) {
        if word_start && needs_space(&self.text, symbol) {
            self.text.push(' ');
        }
        let start = self.text.len();
        self.text.push_str(symbol);
        self.spans.push(Glyph {
            start,
            end: self.text.len(),
            bounds,
        });
        self.bounds = Some(
            self.bounds
                .map_or(bounds, |previous| previous.union(bounds)),
        );
    }

    fn finish(self, to_page: &impl Fn(PageRect) -> PageRect) -> Option<(PageRect, Line)> {
        let area = self.bounds?;
        let bounds = to_page(area);
        let glyphs: Vec<_> = self
            .spans
            .into_iter()
            .filter_map(|glyph| {
                let bounds = to_page(glyph.bounds);
                bounds.valid().then_some(Glyph { bounds, ..glyph })
            })
            .collect();
        (bounds.valid() && !glyphs.is_empty()).then_some((
            area,
            Line {
                text: self.text,
                bounds,
                horizontal: [area.x, area.x + area.width],
                glyphs,
            },
        ))
    }
}

fn needs_space(line: &str, symbol: &str) -> bool {
    let Some(left) = line.chars().next_back() else {
        return false;
    };
    let Some(right) = symbol.chars().next() else {
        return false;
    };
    !is_east_asian(left)
        && !is_east_asian(right)
        && !matches!(left, '(' | '[' | '{' | '“' | '‘')
        && !matches!(
            right,
            '.' | ',' | ':' | ';' | '!' | '?' | ')' | ']' | '}' | '%' | '”' | '’' | '\''
        )
}

fn is_east_asian(c: char) -> bool {
    matches!(c, '\u{2e80}'..='\u{a4cf}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{323af}')
}

pub(super) fn recognize(
    bitmap: &CGContext,
    width: usize,
    height: usize,
    to_page: impl Fn(PageRect) -> PageRect,
) -> Result<OcrPage> {
    let (dylib, models) = bundle_paths()?;
    let dylib = CString::new(dylib.as_os_str().as_bytes())?;
    let models = CString::new(models.as_os_str().as_bytes())?;
    let library = Library::open(&dylib)?;
    macro_rules! load {
        ($name:literal, $fn:ty) => {{
            let address = library.symbol($name)?;
            // The symbol names and signatures below correspond to the pinned Tesseract C API.
            unsafe { std::mem::transmute::<*mut c_void, $fn>(address.as_ptr()) }
        }};
    }
    let create = load!(c"TessBaseAPICreate", unsafe extern "C" fn() -> *mut c_void);
    let destroy = load!(c"TessBaseAPIDelete", unsafe extern "C" fn(*mut c_void));
    let init = load!(
        c"TessBaseAPIInit2",
        unsafe extern "C" fn(*mut c_void, *const c_char, *const c_char, c_int) -> c_int
    );
    let set_psm = load!(
        c"TessBaseAPISetPageSegMode",
        unsafe extern "C" fn(*mut c_void, c_int)
    );
    let set_image = load!(
        c"TessBaseAPISetImage",
        unsafe extern "C" fn(*mut c_void, *const c_uchar, c_int, c_int, c_int, c_int)
    );
    let set_dpi = load!(
        c"TessBaseAPISetSourceResolution",
        unsafe extern "C" fn(*mut c_void, c_int)
    );
    let run = load!(
        c"TessBaseAPIRecognize",
        unsafe extern "C" fn(*mut c_void, *mut c_void) -> c_int
    );
    let result = load!(
        c"TessBaseAPIGetIterator",
        unsafe extern "C" fn(*mut c_void) -> *mut c_void
    );
    let result_free = load!(
        c"TessResultIteratorDelete",
        unsafe extern "C" fn(*mut c_void)
    );
    let page = load!(
        c"TessResultIteratorGetPageIteratorConst",
        unsafe extern "C" fn(*const c_void) -> *const c_void
    );
    let next = load!(
        c"TessResultIteratorNext",
        unsafe extern "C" fn(*mut c_void, c_int) -> c_int
    );
    let text = load!(
        c"TessResultIteratorGetUTF8Text",
        unsafe extern "C" fn(*const c_void, c_int) -> *mut c_char
    );
    let text_free = load!(c"TessDeleteText", unsafe extern "C" fn(*const c_char));
    let beginning = load!(
        c"TessPageIteratorIsAtBeginningOf",
        unsafe extern "C" fn(*const c_void, c_int) -> c_int
    );
    let bounds = load!(
        c"TessPageIteratorBoundingBox",
        unsafe extern "C" fn(
            *const c_void,
            c_int,
            *mut c_int,
            *mut c_int,
            *mut c_int,
            *mut c_int,
        ) -> c_int
    );
    let tess = Object(
        NonNull::new(unsafe { create() }).ok_or("无法初始化离线识别。")?,
        destroy,
    );
    let pixels = NonNull::new(CGBitmapContextGetData(Some(bitmap)).cast::<u8>())
        .ok_or("扫描页图像为空。")?;
    let stride = CGBitmapContextGetBytesPerRow(Some(bitmap));
    let (w, h, stride) = (
        c_int::try_from(width)?,
        c_int::try_from(height)?,
        c_int::try_from(stride)?,
    );
    if unsafe {
        init(
            tess.ptr(),
            models.as_ptr(),
            c"chi_sim+eng".as_ptr(),
            OEM_LSTM_ONLY,
        )
    } != 0
    {
        return Err("离线识别的中英文模型无法载入。".into());
    }
    trace("performing offline recognition");
    unsafe {
        set_psm(tess.ptr(), PSM_AUTO);
        set_image(tess.ptr(), pixels.as_ptr(), w, h, 1, stride);
        set_dpi(tess.ptr(), 200);
    }
    if unsafe { run(tess.ptr(), null_mut()) } != 0 {
        return Err("离线识别未能处理这一页。".into());
    }
    let Some(iter) = NonNull::new(unsafe { result(tess.ptr()) }) else {
        return Ok(finish(Vec::new()));
    };
    let iter = Object(iter, result_free);
    let location = unsafe { page(iter.ptr()) };
    if location.is_null() {
        return Ok(finish(Vec::new()));
    }

    let mut collected = Vec::new();
    let mut line = TextLine::default();
    for _ in 0..MAX_GLYPHS {
        let start_line = unsafe { beginning(location, RIL_TEXTLINE) != 0 };
        if start_line && let Some(previous) = std::mem::take(&mut line).finish(&to_page) {
            collected.push(previous);
            if collected.len() >= MAX_LINES {
                break;
            }
        }
        let raw = unsafe { text(iter.ptr(), RIL_SYMBOL) };
        if !raw.is_null() {
            let symbol = unsafe { CStr::from_ptr(raw) }.to_str();
            if let Ok(symbol) = symbol
                && !symbol.is_empty()
                && !symbol.chars().any(char::is_whitespace)
                && line.text.len() < 8192
            {
                let (mut left, mut top, mut right, mut bottom) = (0, 0, 0, 0);
                if unsafe {
                    bounds(
                        location,
                        RIL_SYMBOL,
                        &mut left,
                        &mut top,
                        &mut right,
                        &mut bottom,
                    )
                } != 0
                {
                    let area = PageRect {
                        x: f64::from(left) / f64::from(w),
                        y: f64::from(h - bottom) / f64::from(h),
                        width: f64::from(right - left) / f64::from(w),
                        height: f64::from(bottom - top) / f64::from(h),
                    };
                    if area.valid() {
                        let word_start = unsafe { beginning(location, RIL_WORD) != 0 };
                        line.push(symbol, word_start, area);
                    }
                }
            }
            unsafe { text_free(raw) };
        }
        if unsafe { next(iter.ptr(), RIL_SYMBOL) } == 0 {
            break;
        }
    }
    if collected.len() < MAX_LINES
        && let Some(last) = line.finish(&to_page)
    {
        collected.push(last);
    }
    trace("offline positions mapped");
    Ok(finish(collected))
}
