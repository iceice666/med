//! Where the images of a Markdown preview come from. The renderer takes a
//! `data:` URL's image from the URL itself and fetches everything else
//! over HTTP, with curl; a file's images are mostly files beside it, given by a path
//! from its folder, which are read from disk here.

use gpui::{Image, ImageFormat, ImageSource, SharedUri};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The images of one Markdown file.
pub struct PreviewImages {
    /// The file's folder, which a relative path is from.
    dir: PathBuf,
    /// The images in `data:` URLs, decoded once: an image is looked up on
    /// every frame. `None` for a URL that is no image.
    embedded: Mutex<HashMap<SharedUri, Option<Arc<Image>>>>,
}

/// Where an image's URL points.
#[derive(Debug, PartialEq)]
enum Place {
    /// A file on this computer.
    File(PathBuf),
    /// An image carried in the URL.
    Data,
    /// Somewhere to fetch it from: GPUI does, with curl (`curl_http`).
    Uri,
}

impl PreviewImages {
    /// The images of the Markdown file at `file`.
    pub fn of(file: &Path) -> Arc<Self> {
        Self::from_dir(file.parent().map(Path::to_path_buf).unwrap_or_default())
    }

    /// Images whose relative paths are from `dir`: a panel's, from the
    /// project's folder.
    pub fn from_dir(dir: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            dir,
            embedded: Mutex::default(),
        })
    }

    /// The folder relative paths are from.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The image `url` gives.
    pub fn source(&self, url: &SharedUri) -> ImageSource {
        match place(&self.dir, url) {
            Place::File(path) => path.into(),
            Place::Data => {
                let mut embedded = self.embedded.lock().unwrap_or_else(|e| e.into_inner());
                let image = embedded
                    .entry(url.clone())
                    .or_insert_with(|| data_image(url))
                    .clone();
                // One that is no image is left to the loader, which says so.
                image.map_or_else(|| url.clone().into(), ImageSource::Image)
            }
            Place::Uri => url.clone().into(),
        }
    }
}

/// Where `url`, in a file in `dir`, points.
fn place(dir: &Path, url: &str) -> Place {
    let url = url.trim();
    match scheme(url).map(str::to_ascii_lowercase).as_deref() {
        None => Place::File(dir.join(file_path(url))),
        Some("file") => {
            let rest = &url["file:".len()..];
            // `file:///a`, `file://localhost/a` and `file:/a` are all `/a`.
            let rest = match rest.strip_prefix("//") {
                Some(rest) => &rest[rest.find('/').unwrap_or(rest.len())..],
                None => rest,
            };
            Place::File(file_path(rest))
        }
        Some("data") => Place::Data,
        Some(_) => Place::Uri,
    }
}

/// The scheme of `url`, if it has one: a letter, then letters, digits, `+`,
/// `-` or `.`, before a `:`. A single letter is a drive, as in `C:\`.
fn scheme(url: &str) -> Option<&str> {
    let (scheme, _) = url.split_once(':')?;
    let mut chars = scheme.chars();
    let first = chars.next()?;
    let valid = first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    (valid && scheme.len() > 1).then_some(scheme)
}

/// The file a URL's path names: without a query or a fragment (as in
/// GitHub's `#gh-dark-mode-only`), and with `%20` and the like decoded.
fn file_path(path: &str) -> PathBuf {
    let end = path.find(['?', '#']).unwrap_or(path.len());
    let decoded = percent_encoding::percent_decode_str(&path[..end]).decode_utf8_lossy();
    PathBuf::from(decoded.as_ref())
}

/// The image in a `data:` URL, in a format GPUI can draw.
fn data_image(url: &str) -> Option<Arc<Image>> {
    let data = data_url::DataUrl::process(url).ok()?;
    let mime = data.mime_type();
    let format = ImageFormat::from_mime_type(&format!("{}/{}", mime.type_, mime.subtype))?;
    let (bytes, _) = data.decode_to_vec().ok()?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

#[cfg(test)]
mod tests {
    use super::{Place, PreviewImages, data_image, place};
    use gpui::{ImageSource, SharedUri};
    use std::path::{Path, PathBuf};

    fn file(path: &str) -> Place {
        Place::File(PathBuf::from(path))
    }

    #[test]
    fn a_path_is_from_the_files_folder() {
        let dir = Path::new("/notes/doc");
        assert_eq!(place(dir, "img.png"), file("/notes/doc/img.png"));
        assert_eq!(place(dir, "./a/b.png"), file("/notes/doc/./a/b.png"));
        assert_eq!(place(dir, "../x.svg"), file("/notes/doc/../x.svg"));
        assert_eq!(place(dir, "/abs/y.png"), file("/abs/y.png"));
    }

    #[test]
    fn a_path_is_decoded_without_its_query_or_fragment() {
        let dir = Path::new("/d");
        assert_eq!(place(dir, "my%20pic.png"), file("/d/my pic.png"));
        assert_eq!(place(dir, "x.png#gh-dark-mode-only"), file("/d/x.png"));
        assert_eq!(place(dir, "x.png?raw=true"), file("/d/x.png"));
        assert_eq!(place(dir, "%23hash.png"), file("/d/#hash.png"));
    }

    #[test]
    fn a_file_url_is_its_path() {
        let dir = Path::new("/d");
        assert_eq!(place(dir, "file:///a/b%20c.png"), file("/a/b c.png"));
        assert_eq!(place(dir, "FILE://localhost/a.png"), file("/a.png"));
        assert_eq!(place(dir, "file:/a.png"), file("/a.png"));
    }

    #[test]
    fn other_urls_are_fetched_or_decoded() {
        let dir = Path::new("/d");
        assert_eq!(place(dir, "https://e.com/a.png"), Place::Uri);
        assert_eq!(place(dir, "http://e.com/a.png"), Place::Uri);
        assert_eq!(
            place(dir, "data:image/png;base64,iVBORw0KGgo="),
            Place::Data
        );
        // A drive letter is no scheme.
        assert!(matches!(place(dir, "C:/x.png"), Place::File(_)));
    }

    #[test]
    fn a_panels_paths_are_from_its_folder() {
        let images = PreviewImages::from_dir(PathBuf::from("/project"));
        assert_eq!(images.dir(), Path::new("/project"));
        let ImageSource::Resource(gpui::Resource::Path(path)) =
            images.source(&SharedUri::from("shots/a.png"))
        else {
            panic!("not a file");
        };
        assert_eq!(&*path, Path::new("/project/shots/a.png"));
    }

    #[test]
    fn a_data_url_is_decoded_once() {
        let images = PreviewImages::of(Path::new("/d/a.md"));
        let url = SharedUri::from("data:image/svg+xml,%3Csvg%3E%3C/svg%3E");
        let (ImageSource::Image(a), ImageSource::Image(b)) =
            (images.source(&url), images.source(&url))
        else {
            panic!("not an image");
        };
        assert!(std::sync::Arc::ptr_eq(&a, &b));
        assert!(data_image("data:text/plain;base64,aGVsbG8=").is_none());
    }
}
