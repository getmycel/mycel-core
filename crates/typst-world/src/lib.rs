//! The Mycel Typst `World`.
//!
//! Typst compilation is pure and synchronous, so this world never performs I/O
//! itself. Everything it can serve lives in memory:
//!
//! - **project files**: the document being edited (`/main.typ`) and its assets
//! - **packages**: Typst Universe or private packages, added as `.tar.gz`
//!   archives or individual files by the host
//! - **the virtual `@mycel/sdk` package**: its source is embedded, and the
//!   data it reads (`/r/...`, `/ctx/...`) comes from the resource cache
//!
//! When compilation touches something that is not available yet (a resource
//! or a package), the world returns a placeholder or an error and records a
//! [`Request`]. The host fetches it (asynchronously, through the Mycel
//! server), calls [`MycelWorld::resolve_resource`] or
//! [`MycelWorld::add_package_archive`] and compiles again. Typst's incremental
//! compilation makes that recompile cheap.

/// Mycel's plugins built into the binary (feature `bundled-plugins`).
#[cfg(feature = "bundled-plugins")]
pub mod bundled;
mod engine;
mod inspect;
mod plugin;
mod regions;
mod template;
mod sdk;

/// Errors returned by [`MycelWorld`] when the host feeds it files or packages.
#[derive(Debug, thiserror::Error)]
pub enum WorldError {
    /// A path could not be turned into a Typst virtual path.
    #[error("invalid path `{path}`: {reason}")]
    InvalidPath {
        /// The offending path.
        path: String,
        /// Why it is invalid.
        reason: String,
    },
    /// A `.typ` file was not valid UTF-8.
    #[error("`{0}` is not valid UTF-8")]
    InvalidUtf8(String),
    /// A package specification like `@preview/name:1.0.0` could not be parsed.
    #[error("invalid package spec `{spec}`: {reason}")]
    InvalidPackageSpec {
        /// The offending spec.
        spec: String,
        /// Why it is invalid.
        reason: String,
    },
    /// A package archive could not be read.
    #[error("malformed package archive: {0}")]
    MalformedArchive(#[from] std::io::Error),
}

pub use engine::{
    CompileOutput, Diagnostic, Engine, ExportError, HtmlOutput, Jump, PagePoint, Severity, SnippetPage,
};
pub use regions::{EditorRegions, PageRect, PlainPage, RangeText, TextArea, TextStyle};
pub use inspect::{FunctionInfo, InspectError, PackageFunctions, ParamDoc, ParamKind};
pub use plugin::{Command, CommandArg, Permissions, PluginError, PluginManifest};
pub use template::{TemplateChoice, TemplateError, TemplateStarter};
pub use sdk::{Request, ResourceResponse, SDK_SPEC, encode_key};

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::str::FromStr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use typst::diag::{FileError, FileResult, PackageError};
use typst::foundations::{Bytes, Datetime, Duration};
use typst::syntax::package::PackageSpec;
use typst::syntax::{FileId, RootedPath, Source, VirtualPath, VirtualRoot};
use typst::text::{Font, FontBook, FontInfo};
use typst_kit::fonts::{FontPath, FontStore};
use typst::utils::LazyHash;
use typst::{Feature, Library, LibraryExt, World};

/// Path of the main document inside the project.
pub const MAIN_PATH: &str = "/main.typ";

/// Lock a mutex, recovering the data if another thread panicked while holding
/// it. The guarded data are caches and request lists, which stay consistent.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A file inside the in-memory project.
enum ProjectFile {
    Source(Source),
    Binary(Bytes),
}

/// A font face in a file on disk, found by [`system_fonts`].
#[derive(Debug, Clone)]
pub struct FontFile {
    /// The font or font collection file.
    pub path: std::path::PathBuf,
    /// The face's index in a collection (0 for a single font).
    pub index: u32,
    /// What Typst needs to pick the face (family, style, weight, coverage).
    pub info: FontInfo,
}

/// The fonts installed on this system, as the `typst` CLI finds them
/// (fontconfig's directories on Linux). Scanning reads each file's metadata
/// once, so callers should keep the result rather than scan per engine.
#[cfg(feature = "system-fonts")]
pub fn system_fonts() -> Vec<FontFile> {
    typst_kit::fonts::system()
        .map(|(path, info)| FontFile { path: path.path, index: path.index, info })
        .collect()
}

/// The project folder that bundled packages sit in, laid out like a
/// `typst --package-path` directory: `/packages/<namespace>/<name>/<version>/..`.
/// A `.mycel` file carries the packages its document uses there, and the
/// world reads a package from it before any other source.
pub const BUNDLED_PACKAGES: &str = "packages";

/// Contents of one package: virtual path (with leading slash) → bytes.
type PackageFiles = HashMap<String, Bytes>;

/// An in-memory Typst [`World`] for Mycel documents. See the crate docs.
pub struct MycelWorld {
    library: LazyHash<Library>,
    /// Font metadata for Typst plus each face, loaded on first use: system
    /// fonts are only read from disk when a document uses them.
    fonts: FontStore,
    main: FileId,
    project: HashMap<FileId, ProjectFile>,
    packages: HashMap<PackageSpec, PackageFiles>,
    /// Parsed sources of package files, so repeated `source()` calls are cheap.
    package_sources: Mutex<HashMap<FileId, Source>>,
    /// Resolved resources, keyed by `(kind, hex key)`.
    resources: HashMap<(String, String), ResourceResponse>,
    /// Host-provided context files served under `/ctx/` (e.g. `page.json`).
    context: HashMap<String, Bytes>,
    today: Option<Datetime>,
    /// Requests recorded during the current compilation.
    requests: Mutex<Vec<Request>>,
    /// Project files (other than `/main.typ`) read since the last
    /// [`MycelWorld::take_read_files`].
    read: Mutex<HashSet<FileId>>,
    /// Packages read since the last [`MycelWorld::take_used_packages`].
    used_packages: Mutex<HashSet<PackageSpec>>,
}

impl Default for MycelWorld {
    fn default() -> Self {
        Self::new()
    }
}

impl MycelWorld {
    /// A world with the default library, the embedded fonts (if enabled) and an
    /// empty `/main.typ`.
    ///
    /// # Panics
    /// Never in practice: the only fallible step parses the constant
    /// [`MAIN_PATH`].
    pub fn new() -> Self {
        #[expect(clippy::expect_used, reason = "MAIN_PATH is a valid constant path")]
        let main = project_id(MAIN_PATH).expect("valid main path");
        let mut project = HashMap::new();
        project.insert(main, ProjectFile::Source(Source::new(main, String::new())));

        let mut world = Self {
            // HTML export is still an in-development Typst feature. Enabling it
            // only adds the `html` module; paged compiles are unchanged.
            library: LazyHash::new(Library::builder().with_features([Feature::Html].into_iter().collect()).build()),
            fonts: FontStore::new(),
            main,
            project,
            packages: HashMap::new(),
            package_sources: Mutex::new(HashMap::new()),
            resources: HashMap::new(),
            context: HashMap::new(),
            today: None,
            requests: Mutex::new(Vec::new()),
            read: Mutex::new(HashSet::new()),
            used_packages: Mutex::new(HashSet::new()),
        };

        #[cfg(feature = "embed-fonts")]
        for data in typst_assets::fonts() {
            world.add_font(data.to_vec());
        }


        world.set_context("page.json", b"{}".to_vec());
        world.set_context("user.json", b"{}".to_vec());
        world
    }

    /// Replace the text of `/main.typ`.
    pub fn set_main(&mut self, text: &str) {
        // A failed fetch is often transient (the network wasn't ready yet);
        // retry it the next time a document is set instead of leaving the
        // document broken until the engine is recreated.
        self.clear_failed_resources();
        let id = self.main;
        self.set_source_at(id, text);
    }

    /// Add or replace a project file. `.typ` files are stored as sources.
    ///
    /// # Errors
    /// Fails if `path` is not a valid virtual path or a `.typ` file is not UTF-8.
    pub fn set_file(&mut self, path: &str, data: Vec<u8>) -> Result<(), WorldError> {
        let id = project_id(path)?;
        let is_typst = std::path::Path::new(path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("typ"));
        if is_typst {
            let text =
                String::from_utf8(data).map_err(|_| WorldError::InvalidUtf8(path.to_string()))?;
            self.set_source_at(id, &text);
        } else {
            self.project.insert(id, ProjectFile::Binary(Bytes::new(data)));
        }
        Ok(())
    }

    /// Remove a project file. Returns whether it existed. `/main.typ` can't
    /// be removed, only emptied with [`MycelWorld::set_main`].
    ///
    /// # Errors
    /// Fails if `path` is not a valid virtual path.
    pub fn remove_file(&mut self, path: &str) -> Result<bool, WorldError> {
        let id = project_id(path)?;
        if id == self.main {
            return Ok(false);
        }
        Ok(self.project.remove(&id).is_some())
    }

    /// The project's Typst sources (`/main.typ` and every `.typ` file).
    pub fn project_sources(&self) -> impl Iterator<Item = &Source> {
        self.project.values().filter_map(|file| match file {
            ProjectFile::Source(source) => Some(source),
            ProjectFile::Binary(_) => None,
        })
    }

    fn set_source_at(&mut self, id: FileId, text: &str) {
        match self.project.get_mut(&id) {
            // Replacing in place keeps span numbering stable where possible,
            // which is what makes incremental compilation effective.
            Some(ProjectFile::Source(source)) => {
                source.replace(text);
            }
            _ => {
                self.project.insert(id, ProjectFile::Source(Source::new(id, text.into())));
            }
        }
    }

    /// Text of `/main.typ`.
    pub fn main_text(&self) -> &str {
        match self.project.get(&self.main) {
            Some(ProjectFile::Source(source)) => source.text(),
            _ => "",
        }
    }

    /// Register a font file (TTF/OTF/TTC). Returns how many faces were added.
    pub fn add_font(&mut self, data: Vec<u8>) -> usize {
        let mut added = 0;
        for font in Font::iter(Bytes::new(data)) {
            let info = font.info().clone();
            self.fonts.push((font, info));
            added += 1;
        }
        added
    }

    /// Register font files on disk (e.g. from [`system_fonts`]). Only their
    /// metadata is kept; a face is read when a document first uses it.
    /// Returns how many faces were added.
    pub fn add_font_files<'a>(&mut self, fonts: impl IntoIterator<Item = &'a FontFile>) -> usize {
        let mut added = 0;
        for font in fonts {
            self.fonts.push((FontPath { path: font.path.clone(), index: font.index }, font.info.clone()));
            added += 1;
        }
        added
    }

    /// Make the faces of family `target` also answer to `alias`, so a
    /// document naming a font Mycel can't ship (`Times New Roman`) gets a
    /// stand-in (`TeX Gyre Termes`) without the unknown-family warning.
    /// Both names are matched case-insensitively. Returns how many faces
    /// now answer to `alias`; 0 when no face has the `target` family.
    pub fn alias_family(&mut self, alias: &str, target: &str) -> usize {
        let target = target.to_lowercase();
        let faces: Vec<usize> = self.fonts.book().select_family(&target).collect();
        let mut added = 0;
        for index in faces {
            let (Some(font), Some(info)) = (self.fonts.font(index), self.fonts.book().info(index).cloned()) else {
                continue;
            };
            self.fonts.push((font, FontInfo { family: alias.to_owned(), ..info }));
            added += 1;
        }
        added
    }

    /// Add a package from a `.tar.gz` archive, as served by Typst Universe.
    /// Returns the number of files in the package.
    ///
    /// # Errors
    /// Fails on an invalid spec, a corrupt archive or invalid paths inside it.
    pub fn add_package_archive(&mut self, spec: &str, archive: &[u8]) -> Result<usize, WorldError> {
        let spec = parse_spec(spec)?;
        let mut files = PackageFiles::new();
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
        for entry in tar.entries()? {
            let mut entry = entry?;
            if !entry.header().entry_type().is_file() {
                continue;
            }
            let path = entry.path()?.to_string_lossy().into_owned();
            let vpath = virtual_path(&path)?;
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            files.insert(vpath.get_with_slash().to_string(), Bytes::new(data));
        }
        let count = files.len();
        self.packages.insert(spec, files);
        lock(&self.package_sources).clear();
        Ok(count)
    }

    /// Add a single file to a package (useful for local/private packages).
    ///
    /// # Errors
    /// Fails on an invalid spec or path.
    pub fn add_package_file(
        &mut self,
        spec: &str,
        path: &str,
        data: Vec<u8>,
    ) -> Result<(), WorldError> {
        let spec = parse_spec(spec)?;
        let vpath = virtual_path(path)?;
        self.packages
            .entry(spec)
            .or_default()
            .insert(vpath.get_with_slash().to_string(), Bytes::new(data));
        lock(&self.package_sources).clear();
        Ok(())
    }

    /// Whether a package is available.
    pub fn has_package(&self, spec: &str) -> bool {
        PackageSpec::from_str(spec).is_ok_and(|s| self.packages.contains_key(&s))
    }

    /// The paths of a loaded package's files (with a leading slash, e.g.
    /// `/template/main.typ`), sorted; `None` if the package isn't loaded.
    pub fn package_paths(&self, spec: &str) -> Option<Vec<String>> {
        let files = self.packages.get(&PackageSpec::from_str(spec).ok()?)?;
        let mut paths: Vec<String> = files.keys().cloned().collect();
        paths.sort();
        Some(paths)
    }

    /// A file of a loaded package, by its path with a leading slash.
    pub fn package_bytes(&self, spec: &str, path: &str) -> Option<&[u8]> {
        let files = self.packages.get(&PackageSpec::from_str(spec).ok()?)?;
        files.get(path).map(Bytes::as_slice)
    }

    /// Store the response for a resource requested through `@mycel/sdk`.
    pub fn resolve_resource(&mut self, kind: &str, key: &str, response: ResourceResponse) {
        self.resources.insert((kind.into(), key.into()), response);
    }

    /// Forget all cached resources (e.g. the user pressed "refresh").
    pub fn clear_resources(&mut self) {
        self.resources.clear();
    }

    /// Forget resources whose fetch failed, so the next compile asks for them
    /// again. A network failure can be transient, and keeping it would leave
    /// the document showing the error until the engine is recreated.
    pub fn clear_failed_resources(&mut self) {
        self.resources
            .retain(|_, response| matches!(response, ResourceResponse::Ok { .. }));
    }

    /// Set a context file served at `@mycel/sdk` `/ctx/<name>`.
    pub fn set_context(&mut self, name: &str, data: Vec<u8>) {
        self.context.insert(name.into(), Bytes::new(data));
    }

    /// Set the date returned by `datetime.today()`.
    pub fn set_today(&mut self, year: i32, month: u8, day: u8) {
        self.today = Datetime::from_ymd(year, month, day);
    }

    /// Requests recorded since the last call; clears the list.
    pub fn take_requests(&self) -> Vec<Request> {
        std::mem::take(&mut *lock(&self.requests))
    }

    /// The project files compiles read since the last call, as absolute
    /// paths (`/assets/photo.png`), sorted; `/main.typ` is left out.
    ///
    /// Typst's incremental compilation re-checks every file a cached result
    /// depends on, so a compile reports all the files it used, not only the
    /// ones whose results weren't cached.
    pub fn take_read_files(&self) -> Vec<String> {
        let mut paths: Vec<String> = std::mem::take(&mut *lock(&self.read))
            .into_iter()
            .map(|id| id.vpath().get_with_slash().to_string())
            .collect();
        paths.sort_unstable();
        paths
    }

    /// Note that a compile read file `id`: a project file, or a file of a package.
    fn record_read(&self, id: FileId) {
        match id.root() {
            VirtualRoot::Project => {
                if id != self.main {
                    lock(&self.read).insert(id);
                }
            }
            VirtualRoot::Package(spec) => {
                lock(&self.used_packages).insert(spec.clone());
                // A bundled package's file is a project file too: the document uses it.
                // Checked here, not where it's loaded: parsed sources are cached.
                if let Some(bundled) = self.bundled_package_id(spec, id.vpath()) {
                    lock(&self.read).insert(bundled);
                }
            }
        }
    }

    /// The packages read since the last call (`@preview/charged-ieee:0.1.4`),
    /// sorted. `@mycel/sdk` is left out: it is made by the host, not a
    /// package that could be bundled (built-in plugins like
    /// `@mycel/github-card` are ordinary packages and are included).
    pub fn take_used_packages(&self) -> Vec<String> {
        let mut specs: Vec<String> = std::mem::take(&mut *lock(&self.used_packages))
            .into_iter()
            .filter(|spec| spec != &*SDK_SPEC)
            .map(|spec| spec.to_string())
            .collect();
        specs.sort_unstable();
        specs
    }

    /// The project file that bundles file `vpath` of package `spec`
    /// (`/packages/<namespace>/<name>/<version>/<vpath>`), if the project has it.
    fn bundled_package_id(&self, spec: &PackageSpec, vpath: &VirtualPath) -> Option<FileId> {
        let path = format!(
            "/{BUNDLED_PACKAGES}/{}/{}/{}{}",
            spec.namespace,
            spec.name,
            spec.version,
            vpath.get_with_slash()
        );
        let id = project_id(&path).ok()?;
        self.project.contains_key(&id).then_some(id)
    }

    /// A file of package `spec` from the project's bundled packages, if there.
    fn bundled_package_file(&self, spec: &PackageSpec, vpath: &VirtualPath) -> Option<Bytes> {
        match self.project.get(&self.bundled_package_id(spec, vpath)?)? {
            ProjectFile::Binary(bytes) => Some(bytes.clone()),
            ProjectFile::Source(source) => Some(Bytes::from_string(source.text().to_string())),
        }
    }

    pub(crate) fn request(&self, request: Request) {
        let mut requests = lock(&self.requests);
        if !requests.contains(&request) {
            requests.push(request);
        }
    }

    /// Bytes of a package file, recording a request if the package is missing.
    fn package_file(&self, spec: &PackageSpec, vpath: &VirtualPath) -> FileResult<Bytes> {
        if spec == &*SDK_SPEC {
            return sdk::file(self, vpath);
        }
        // A package the document brought along wins: it is exactly what it was written with.
        if let Some(bytes) = self.bundled_package_file(spec, vpath) {
            return Ok(bytes);
        }
        let Some(files) = self.packages.get(spec) else {
            self.request(Request::Package { spec: spec.to_string() });
            return Err(FileError::Package(PackageError::Other(Some(
                "package is being downloaded".into(),
            ))));
        };
        files
            .get(vpath.get_with_slash())
            .cloned()
            .ok_or_else(|| FileError::NotFound(vpath.get_without_slash().into()))
    }
}

fn virtual_path(path: &str) -> Result<VirtualPath, WorldError> {
    VirtualPath::new(path)
        .map_err(|e| WorldError::InvalidPath { path: path.to_string(), reason: e.to_string() })
}

fn parse_spec(spec: &str) -> Result<PackageSpec, WorldError> {
    PackageSpec::from_str(spec).map_err(|e| WorldError::InvalidPackageSpec {
        spec: spec.to_string(),
        reason: e.to_string(),
    })
}

fn project_id(path: &str) -> Result<FileId, WorldError> {
    Ok(FileId::new(RootedPath::new(VirtualRoot::Project, virtual_path(path)?)))
}

impl World for MycelWorld {
    fn library(&self) -> &LazyHash<Library> {
        &self.library
    }

    fn book(&self) -> &LazyHash<FontBook> {
        self.fonts.book()
    }

    fn main(&self) -> FileId {
        self.main
    }

    fn source(&self, id: FileId) -> FileResult<Source> {
        self.record_read(id);
        match id.root() {
            VirtualRoot::Project => match self.project.get(&id) {
                Some(ProjectFile::Source(source)) => Ok(source.clone()),
                Some(ProjectFile::Binary(_)) => Err(FileError::NotSource),
                None => Err(FileError::NotFound(id.vpath().get_without_slash().into())),
            },
            VirtualRoot::Package(spec) => {
                if let Some(source) = lock(&self.package_sources).get(&id) {
                    return Ok(source.clone());
                }
                let bytes = self.package_file(spec, id.vpath())?;
                let text = std::str::from_utf8(&bytes).map_err(|_| FileError::InvalidUtf8)?;
                let source = Source::new(id, text.into());
                // Virtual SDK data files change between compiles; only cache
                // real package sources.
                if spec != &*SDK_SPEC {
                    lock(&self.package_sources).insert(id, source.clone());
                }
                Ok(source)
            }
        }
    }

    fn file(&self, id: FileId) -> FileResult<Bytes> {
        self.record_read(id);
        match id.root() {
            VirtualRoot::Project => match self.project.get(&id) {
                Some(ProjectFile::Binary(bytes)) => Ok(bytes.clone()),
                Some(ProjectFile::Source(source)) => {
                    Ok(Bytes::from_string(source.text().to_string()))
                }
                None => Err(FileError::NotFound(id.vpath().get_without_slash().into())),
            },
            VirtualRoot::Package(spec) => self.package_file(spec, id.vpath()),
        }
    }

    fn font(&self, index: usize) -> Option<Font> {
        self.fonts.font(index)
    }

    fn today(&self, _offset: Option<Duration>) -> Option<Datetime> {
        self.today
    }
}

impl typst_ide::IdeWorld for MycelWorld {
    fn upcast(&self) -> &dyn World {
        self
    }
}
