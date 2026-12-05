use crate::store::Result;
use serde::Serialize;
use windows::{
    Graphics::Imaging::{BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat},
    Media::Ocr::OcrEngine,
    Storage::Streams::{DataWriter, InMemoryRandomAccessStream},
    Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
};

#[derive(Serialize)]
pub struct Word {
    text: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

struct Runtime;
impl Runtime {
    fn start() -> Result<Self> {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
        Ok(Self)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

pub fn recognize(png: &[u8]) -> Result<Vec<Vec<Word>>> {
    if png.len() < 24 || !png.starts_with(b"\x89PNG\r\n\x1a\n") || &png[12..16] != b"IHDR" {
        return Err("扫描页图像格式无效。".into());
    }
    let width = u32::from_be_bytes(png[16..20].try_into()?);
    let height = u32::from_be_bytes(png[20..24].try_into()?);
    if !(1..=2400).contains(&width) || !(1..=2400).contains(&height) {
        return Err("扫描页超出可识别的尺寸。".into());
    }
    let _runtime = Runtime::start()?;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages()
        .map_err(|_| "Windows 缺少与当前语言匹配的文字识别组件。")?;
    let stream = InMemoryRandomAccessStream::new()?;
    let writer = DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0)?)?;
    writer.WriteBytes(png)?;
    let saved = writer.StoreAsync()?.join()? as usize;
    if saved != png.len() {
        return Err("扫描页未完整载入。".into());
    }
    writer.FlushAsync()?.join()?;
    let _ = writer.DetachStream()?;
    stream.Seek(0)?;
    let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let bitmap = decoder
        .GetSoftwareBitmapConvertedAsync(BitmapPixelFormat::Bgra8, BitmapAlphaMode::Ignore)?
        .join()?;
    let results = engine.RecognizeAsync(&bitmap)?.join()?;
    let mut recognized = Vec::new();
    for line in results.Lines()? {
        let mut words = Vec::new();
        for word in line.Words()? {
            let bounds = word.BoundingRect()?;
            let text = word.Text()?.to_string();
            if !text.trim().is_empty() && bounds.Width > 0.0 && bounds.Height > 0.0 {
                words.push(Word {
                    text,
                    x: bounds.X / width as f32,
                    y: bounds.Y / height as f32,
                    width: bounds.Width / width as f32,
                    height: bounds.Height / height as f32,
                });
            }
        }
        if !words.is_empty() {
            recognized.push(words);
        }
    }
    Ok(recognized)
}
