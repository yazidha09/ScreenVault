//! Reading PDF files: their pages as pictures, drawn by Windows itself, so that text can be read from them
//! like from a screenshot. That works for every PDF, scanned or flattened ones too, whose text is only a
//! picture. PDFs are searched only when the user switches that on (`Settings::search_pdfs`).

use crate::error::{invalid, Result};
use image::DynamicImage;
use std::path::Path;

/// Wide enough for small print to be read, as if scanned at about 190 dpi.
pub const READ_WIDTH: u32 = 1600;
/// Pages beyond this are not read: a book would keep the computer busy for an hour.
pub const MAX_PAGES: u32 = 300;
/// Larger files are left out. They are read into memory whole.
pub const MAX_BYTES: u64 = 300 << 20;

pub fn is_pdf(header: &[u8]) -> bool {
    header.starts_with(b"%PDF-")
}

pub fn has_pdf_extension(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
}

/// The text of every page, at most `MAX_PAGES`, between them a form feed: page `n` follows the `n - 1`th.
pub const PAGE_BREAK: char = '\u{c}';

/// The page of `text` (whose pages are separated by `PAGE_BREAK`) where `at`, a byte offset, falls: from 1.
pub fn page_at(text: &str, at: usize) -> u32 {
    let at = at.min(text.len());
    1 + text.as_bytes()[..at].iter().filter(|b| **b == PAGE_BREAK as u8).count() as u32
}

#[cfg(windows)]
mod imp {
    use super::*;
    use windows::Data::Pdf::{PdfDocument, PdfPage, PdfPageRenderOptions};
    use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};

    /// An open PDF, and the copy in memory it is read from.
    pub struct Document(PdfDocument, InMemoryRandomAccessStream);

    impl Drop for Document {
        fn drop(&mut self) {
            let _ = self.1.Close();
        }
    }

    impl Document {
        pub fn open(path: &Path) -> Result<Self> {
            let size = std::fs::metadata(path)?.len();
            if size > MAX_BYTES {
                return invalid(format!("The PDF is larger than {} MB.", MAX_BYTES >> 20));
            }
            let bytes = std::fs::read(path)?;
            if !is_pdf(&bytes) {
                return invalid("This is not a PDF.");
            }
            join_mta();
            let stream = InMemoryRandomAccessStream::new()?;
            let writer = DataWriter::CreateDataWriter(&stream)?;
            writer.WriteBytes(&bytes)?;
            writer.StoreAsync()?.join()?;
            writer.DetachStream()?;
            stream.Seek(0)?;
            match PdfDocument::LoadFromStreamAsync(&stream)?.join() {
                Ok(doc) => Ok(Self(doc, stream)),
                // Mostly PDFs that need a password to be opened.
                Err(e) => invalid(format!("The PDF cannot be opened: {}", e.message())),
            }
        }

        pub fn pages(&self) -> Result<u32> {
            Ok(self.0.PageCount()?)
        }

        /// Page `index`, from 0, `width` pixels wide.
        pub fn render(&self, index: u32, width: u32) -> Result<DynamicImage> {
            if index >= self.pages()? {
                return invalid("The PDF has no such page.");
            }
            draw(&self.0.GetPage(index)?, width)
        }
    }

    fn draw(page: &PdfPage, width: u32) -> Result<DynamicImage> {
        let options = PdfPageRenderOptions::new()?;
        options.SetDestinationWidth(width)?;
        let out = InMemoryRandomAccessStream::new()?;
        page.RenderWithOptionsToStreamAsync(&out, &options)?.join()?;
        let size = out.Size()? as u32;
        out.Seek(0)?;
        let reader = DataReader::CreateDataReader(&out)?;
        reader.LoadAsync(size)?.join()?;
        let mut png = vec![0; size as usize];
        reader.ReadBytes(&mut png)?;
        let _ = reader.Close(); // and the stream with it
        let _ = page.Close();
        // Drawn as PNG with a white page under it; nothing is see-through.
        Ok(DynamicImage::ImageRgb8(image::load_from_memory(&png)?.into_rgb8()))
    }

    /// Windows' own objects need this on threads that did not ask for it.
    fn join_mta() {
        use windows::Win32::System::Com::CoIncrementMTAUsage;
        static JOINED: std::sync::Once = std::sync::Once::new();
        // SAFETY: only keeps the apartment alive for the rest of the run, which is what is wanted.
        JOINED.call_once(|| drop(unsafe { CoIncrementMTAUsage() }));
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub struct Document;

    impl Document {
        pub fn open(_: &Path) -> Result<Self> {
            invalid("PDFs can only be read on Windows.")
        }
        pub fn pages(&self) -> Result<u32> {
            Ok(0)
        }
        pub fn render(&self, _: u32, _: u32) -> Result<DynamicImage> {
            invalid("PDFs can only be read on Windows.")
        }
    }
}

pub use imp::Document;

/// The first page, as the picture that stands for the whole PDF.
pub fn first_page(path: &Path) -> Result<DynamicImage> {
    Document::open(path)?.render(0, READ_WIDTH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_are_counted_from_one() {
        let text = "intro\u{c}second page\u{c}third";
        assert_eq!(page_at(text, 0), 1);
        assert_eq!(page_at(text, text.find("second").unwrap()), 2);
        assert_eq!(page_at(text, text.find("third").unwrap()), 3);
        assert_eq!(page_at(text, 1000), 3);
    }
}
