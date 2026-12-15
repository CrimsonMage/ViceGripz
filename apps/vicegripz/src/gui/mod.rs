//! The window: the dump's file tree at the left, the file picked in the
//! middle (a texture database's entries and the picture of one, an
//! archive's header and shader records with the text of one), and a status
//! line that says what is not read and why. Files are opened and decoded
//! on a background thread; pictures are kept up to a fixed amount.

mod audio_out;
mod background;
mod capture;
mod chrome;
mod daylight;
mod effect_assets;
mod frames;
mod gpu;
mod icons;
mod items;
mod kit;
mod lamps;
mod models;
mod places;
mod shaders;
mod snap;
mod state;
mod streamer;
mod textures;
mod theme;
mod tree;
mod view3d;
mod view_textures;
mod wind;
mod worker;
mod world;

pub use gpu::title::command as title_render;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, anyhow};
use eframe::egui;

use self::items::ItemsView;
use self::models::ModelsView;
use self::shaders::ArchiveView;
use self::state::State;
pub use self::textures::Channel;
use self::textures::TextureView;
use self::tree::{Tree, size_text};
use self::worker::{Job, Opened, Reply, Worker};
use self::world::WorldView;

enum Content {
    Nothing,
    /// A file is being opened.
    Opening,
    Textures(Box<TextureView>),
    Archive(Box<ArchivePane>),
    /// A line about a file with nothing to show.
    Note(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PaneTab {
    Payloads,
    Records,
    World,
    Models,
}

/// An archive: its payloads as a scan found them, its shader records,
/// and the world its maps place.
struct ArchivePane {
    records: ArchiveView,
    items: ItemsView,
    world: WorldView,
    models: ModelsView,
    tab: PaneTab,
    /// A texture to show, asked for by the Models view: its database and
    /// its number there.
    open_texture: Option<(PathBuf, usize)>,
}

impl ArchivePane {
    fn show(
        &mut self,
        ui: &mut egui::Ui,
        worker: &mut Worker,
        state: &mut State,
    ) -> Option<String> {
        match self.tab {
            PaneTab::Records => self.records.show(ui, worker),
            PaneTab::Payloads => self.items.show(ui, worker, state),
            PaneTab::World => self.world.show(ui),
            PaneTab::Models => {
                let (status, action) = self.models.show(ui, &mut self.world, state);
                match action {
                    Some(models::Action::Texture(path, n)) => self.open_texture = Some((path, n)),
                    Some(models::Action::World) => self.tab = PaneTab::World,
                    None => {}
                }
                status
            }
        }
    }

    /// Shows the world; an index that is kept is read at once.
    fn open_world(&mut self, ctx: &egui::Context) {
        self.tab = PaneTab::World;
        if self.world.has_index() {
            self.world.start(ctx);
        }
    }
}

pub struct App {
    worker: Worker,
    cache: PathBuf,
    state: State,
    tree: Tree,
    selected: Option<PathBuf>,
    /// The ticket of the file being opened.
    opening: Option<u64>,
    content: Content,
    status: String,
    /// The last frames' times, in a line (`frames.rs`).
    pub frames: String,
    /// The files' panel unfolded or folded this session (Ctrl+B, its
    /// chevron); else the choice remembered, else folded once a file is
    /// open and unfolded before.
    pub files_open: Option<bool>,
    /// The frame times are shown in the status bar.
    show_frames: bool,
    /// The self-test folded the side panels (`foldside`): not remembered.
    side_by_test: bool,
    /// An entry to pick once the file is open.
    then_entry: Option<usize>,
    /// Texture databases open as thumbnails.
    pub thumbnails: bool,
    /// The channel a texture is shown by.
    pub channel: textures::Channel,
    /// The dump's folder, and its texture databases once something
    /// needed them.
    root: PathBuf,
    library: worker::SharedLibrary,
    /// A region of the world to show once the archive is open: x, y,
    /// radius.
    pub then_world: Option<[f32; 3]>,
    /// Steps the world view does once for the self-test.
    pub smoke: Vec<String>,
    /// A folder of patch files to read once the world is open.
    pub patches: Option<PathBuf>,
}

impl App {
    /// `wake` has the window drawn again; the worker calls it.
    pub fn new(root: &Path, cache: &Path, wake: impl Fn() + Send + 'static) -> App {
        let mut state = State::load(cache);
        if state.folder.as_deref() != Some(root) {
            state.folder = Some(root.to_path_buf());
            state.save();
        }
        App {
            worker: Worker::start(wake),
            cache: cache.to_path_buf(),
            state,
            tree: Tree::new(root),
            selected: None,
            opening: None,
            content: Content::Nothing,
            frames: String::new(),
            files_open: None,
            show_frames: true,
            side_by_test: false,
            status: "Pick a file. Texture databases (.ttpf) and archives (.rpf) are read.".into(),
            then_entry: None,
            thumbnails: false,
            channel: textures::Channel::Rgb,
            root: root.to_path_buf(),
            library: Arc::default(),
            then_world: None,
            smoke: Vec::new(),
            patches: None,
        }
    }

    pub fn open(&mut self, path: PathBuf) {
        self.opening = Some(self.worker.send(Job::Open {
            path: path.clone(),
            cache: self.cache.clone(),
        }));
        self.status = format!("Opening {} ...", path.display());
        self.selected = Some(path);
        self.content = Content::Opening;
    }

    /// Picks entry `index` of the open file, or of the file being opened
    /// once it is.
    pub fn select_entry(&mut self, index: usize) {
        match &mut self.content {
            Content::Textures(view) => view.select_and_show(index),
            Content::Archive(pane) if pane.tab == PaneTab::Records => {
                pane.records.select(index, &mut self.worker)
            }
            Content::Archive(pane) => pane.items.select(index, &mut self.worker),
            _ => self.then_entry = Some(index),
        }
    }

    /// Nothing is being opened or decoded.
    /// The picture a view's self-test step waits for (`snap.rs`).
    fn snap_wanted(&self) -> Option<String> {
        let Content::Archive(pane) = &self.content else {
            return None;
        };
        pane.models.snap_wanted().or_else(|| pane.world.snap.clone())
    }

    /// The picture is written: the view's steps go on.
    fn snap_written(&mut self) {
        if let Content::Archive(pane) = &mut self.content {
            pane.models.snap_written();
            pane.world.snap = None;
        }
    }

    pub fn settled(&self) -> bool {
        match &self.content {
            Content::Opening => false,
            Content::Textures(view) => view.settled(),
            Content::Archive(pane) => {
                let models = pane.tab != PaneTab::Models || pane.models.settled();
                pane.records.settled() && pane.items.settled() && pane.world.settled() && models
            }
            Content::Nothing | Content::Note(_) => true,
        }
    }

    fn pane(&mut self, path: &Path, mut content: Box<worker::ArchiveContent>) -> ArchivePane {
        let index = content.index.take();
        let world = WorldView::new(&self.cache, &self.root);
        let items = ItemsView::new(
            path,
            Arc::clone(&content.file),
            &self.cache,
            index,
            &self.root,
            Arc::clone(&self.library),
        );
        let records = ArchiveView::new(content);
        let tab = if !items.has_items() && records.has_records() {
            PaneTab::Records
        } else {
            PaneTab::Payloads
        };
        let records_ok = records.has_records();
        // The self-test's folding: `foldfiles`, `foldside` (anywhere in
        // the steps).
        let fold_side = self.smoke.iter().any(|s| s == "foldside");
        if self.smoke.iter().any(|s| s == "foldfiles") {
            self.files_open = Some(false);
        }
        self.smoke.retain(|s| s != "foldfiles" && s != "foldside");
        let mut pane = ArchivePane {
            records,
            items,
            world,
            models: ModelsView::new(&self.cache, &self.root),
            tab,
            open_texture: None,
        };
        // The side panels as last chosen, unless the self-test folds them.
        self.side_by_test |= fold_side;
        let side_open = !fold_side && self.state.side.unwrap_or(true);
        pane.world.side_open = side_open;
        pane.models.set_side_open(side_open);
        if self.smoke.first().is_some_and(|s| s == "records") && records_ok {
            self.smoke.remove(0);
            pane.tab = PaneTab::Records;
        }
        if self.smoke.first().is_some_and(|s| s == "models") && self.then_world.is_none() {
            pane.models.smoke = std::mem::take(&mut self.smoke).split_off(1);
            pane.tab = PaneTab::Models;
        }
        if let Some(region) = self.then_world.take() {
            pane.world.smoke = std::mem::take(&mut self.smoke);
            pane.world.patches_when_ready(self.patches.take());
            pane.world.region_when_ready(region);
            pane.tab = PaneTab::World;
        }
        pane
    }

    fn opened(&mut self, path: &Path, result: Result<Opened, String>) {
        self.content = match result {
            Ok(Opened::Textures(file)) => {
                let mut view = TextureView::new(file, self.thumbnails);
                view.channel = self.channel;
                Content::Textures(Box::new(view))
            }
            Ok(Opened::Archive(content)) => Content::Archive(Box::new(self.pane(path, content))),
            Ok(Opened::Other { size }) => Content::Note(format!(
                "{}: {}, not a kind of file this viewer reads.",
                path.display(),
                size_text(size)
            )),
            Err(e) => Content::Note(format!("{}: {e}", path.display())),
        };
        self.status = String::new();
        if let Some(index) = self.then_entry.take() {
            self.select_entry(index);
        }
    }

    /// Starts what a pane asked for at its opening needs a frame for.
    fn start_world(&mut self, ctx: &egui::Context) {
        if let Content::Archive(pane) = &mut self.content
            && pane.tab == PaneTab::World
        {
            pane.world.start(ctx);
        }
    }

    fn poll(&mut self, ctx: &egui::Context) {
        while let Some((ticket, reply)) = self.worker.poll() {
            match (reply, &mut self.content) {
                (Reply::Opened(path, result), _) if self.opening == Some(ticket) => {
                    self.opening = None;
                    self.opened(&path, result);
                }
                (Reply::Image(result), Content::Textures(view)) => view.picture(ticket, result),
                (Reply::Thumb(index, result), Content::Textures(view)) => {
                    view.thumb(ctx, index, result)
                }
                (Reply::Text(result), Content::Archive(pane)) => pane.records.text(ticket, result),
                (Reply::Preview(result), Content::Archive(pane)) => {
                    pane.items.preview(ticket, result)
                }
                (Reply::Sound(result), Content::Archive(pane)) => pane.items.sound(ticket, result),
                (Reply::Exported(result), Content::Archive(pane)) => pane.items.exported(result),
                _ => {}
            }
        }
    }

    /// Draws one frame.
    pub fn show(&mut self, ui: &mut egui::Ui) {
        self.poll(ui.ctx());
        self.start_world(ui.ctx());
        let settled = self.settled();
        self.app_bar(ui);
        self.status_bar(ui, settled);
        self.folding_keys(ui.ctx());
        let clicked = if self.files_shown() {
            egui::Panel::left("files")
                .default_size(320.0)
                .size_range(200.0..=600.0)
                .frame(theme::side_frame())
                .show_separator_line(false)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if theme::chevron(ui, "\u{2039}", &format!("Fold the files ({})", kit::shortcut(ui.ctx(), false, "B"))) {
                            self.choose_files(false);
                        }
                        theme::section(ui, "Dump");
                    });
                    self.tree.show(ui, self.selected.as_deref())
                })
                .inner
        } else {
            let name = self.selected.as_ref().and_then(|p| p.file_name()).map_or_else(|| "files".to_owned(), |n| n.to_string_lossy().into_owned());
            egui::Panel::left("files-folded").exact_size(30.0).resizable(false).frame(theme::strip_frame()).show(ui, |ui| {
                if theme::folded_strip(ui, "\u{203a}", &name, &format!("Show the files ({})", kit::shortcut(ui.ctx(), false, "B"))) {
                    self.choose_files(true);
                }
            });
            None
        };
        if let Some(path) = clicked {
            self.open(path);
        }
        let status = egui::CentralPanel::default()
            .frame(theme::central_frame())
            .show(ui, |ui| self.content(ui))
            .inner;
        if let Some(status) = status {
            self.status = status;
        }
        self.remember_side();
        let wanted = match &mut self.content {
            Content::Archive(pane) => pane.open_texture.take(),
            _ => None,
        };
        if let Some((path, entry)) = wanted {
            self.open(path);
            self.select_entry(entry);
        }
    }

    /// Whether the dump's files are unfolded at the left: as chosen this
    /// session, else as remembered, else only while no file is open (so
    /// there is something to pick).
    fn files_shown(&self) -> bool {
        let nothing_open = self.selected.is_none();
        match self.files_open {
            Some(open) => open,
            None if nothing_open => true,
            None => self.state.files.unwrap_or(false),
        }
    }

    /// The user folded or unfolded the files: kept for the session and
    /// remembered.
    fn choose_files(&mut self, open: bool) {
        self.files_open = Some(open);
        self.state.files = Some(open);
        self.state.save();
    }

    /// The command key (Ctrl, or Cmd on macOS) and B folds or unfolds
    /// the files; with Shift, the side panel of the view shown (the
    /// World's inspector, the Models view's list or inspector).
    fn folding_keys(&mut self, ctx: &egui::Context) {
        let (side, files) = ctx.input_mut(|i| {
            let side = i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::B));
            (side, i.consume_shortcut(&egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::B)))
        });
        if files {
            self.choose_files(!self.files_shown());
        }
        if side && let Some(open) = self.side_open() {
            self.set_side_open(!open);
        }
    }

    /// Whether the side panel of the view shown is unfolded (the World's
    /// inspector, the Models view's list or inspector); `None` for a view
    /// without one.
    fn side_open(&self) -> Option<bool> {
        let Content::Archive(pane) = &self.content else {
            return None;
        };
        match pane.tab {
            PaneTab::World => Some(pane.world.side_open),
            PaneTab::Models => Some(pane.models.side_open()),
            _ => None,
        }
    }

    /// Unfolds or folds the side panels of the World and Models views
    /// together.
    fn set_side_open(&mut self, open: bool) {
        if let Content::Archive(pane) = &mut self.content {
            pane.world.side_open = open;
            pane.models.set_side_open(open);
        }
    }

    /// Remembers the side panels' folding once it changed (by the keys
    /// or a panel's own chevron), and applies it to both views.
    fn remember_side(&mut self) {
        let Some(open) = self.side_open() else {
            return;
        };
        if !self.side_by_test && self.state.side != Some(open) && (self.state.side.is_some() || !open) {
            self.state.side = Some(open);
            self.state.save();
        }
        self.set_side_open(open);
    }

    fn content(&mut self, ui: &mut egui::Ui) -> Option<String> {
        match &mut self.content {
            Content::Nothing => None,
            Content::Opening => {
                ui.spinner();
                None
            }
            Content::Textures(view) => view.show(ui, &mut self.worker, &mut self.state),
            Content::Archive(pane) => pane.show(ui, &mut self.worker, &mut self.state),
            Content::Note(note) => {
                ui.label(note.as_str());
                Some(note.clone())
            }
        }
    }
}

/// Takes a picture of the window once it has settled, then closes it.
struct Shot {
    started: std::time::Instant,
    out: PathBuf,
    frames: u32,
    asked: bool,
    done: Arc<AtomicBool>,
}

/// Frames to draw after the content settled, so the picture is on screen.
const SETTLE_FRAMES: u32 = 10;
/// The time after which a picture is taken whatever the state.
const GIVE_UP: std::time::Duration = std::time::Duration::from_secs(900);

struct Window {
    app: App,
    shot: Option<Shot>,
    frames: frames::Frames,
    capture: Option<capture::Capture>,
    /// The picture a self-test step asked for, being taken.
    snapping: Option<snap::Snapping>,
}

impl Drop for Window {
    fn drop(&mut self) {
        self.frames.write();
    }
}

impl Window {
    /// Takes the pictures the self-test's steps ask for (`snap.rs`);
    /// whether one is being taken.
    fn snap(&mut self, ctx: &egui::Context) -> bool {
        if let Some(snapping) = &mut self.snapping {
            if snapping.tick(ctx, SETTLE_FRAMES) {
                self.snapping = None;
                self.app.snap_written();
            }
            return true;
        }
        let Some(name) = self.app.snap_wanted() else {
            return false;
        };
        let out = snap::file(&name, self.shot.as_ref().map(|s| s.out.as_path()));
        if let Err(e) = vg_content::ensure_outside_repo(&out) {
            eprintln!("{e:#}");
            self.app.snap_written();
            return false;
        }
        self.snapping = Some(snap::Snapping::new(out));
        ctx.request_repaint();
        true
    }

    fn shoot(&mut self, ctx: &egui::Context) {
        if self.snap(ctx) {
            return;
        }
        let Some(shot) = &mut self.shot else {
            return;
        };
        ctx.request_repaint();
        if shot.done.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        shot.frames = if self.app.settled() {
            shot.frames + 1
        } else {
            shot.frames.max(SETTLE_FRAMES) + 1
        };
        let ready = self.app.settled() && shot.frames > SETTLE_FRAMES;
        if shot.asked || !(ready || shot.started.elapsed() > GIVE_UP) {
            return;
        }
        shot.asked = true;
        // The time to settle and what is on the GPU, for measuring.
        println!("picture after {:.2} s: {}", shot.started.elapsed().as_secs_f64(), self.app.status);
        let (out, done) = (shot.out.clone(), Arc::clone(&shot.done));
        ctx.request_screenshot(move |image| {
            let picture = vg_content::pixels::Image {
                width: image.resolution()[0] as u32,
                height: image.resolution()[1] as u32,
                rgba: image.as_raw().to_vec(),
            };
            if let Err(e) = crate::export::write_png(&out, &picture) {
                eprintln!("{e:#}");
            }
            done.store(true, Ordering::Release);
        });
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.frames.begin();
        self.frames.busy_us = frame.info().cpu_usage.map_or(0, |s| (s * 1e6) as u64);
        self.app.frames = self.frames.readout();
        self.app.show(ui);
        pace_present(ui.ctx());
        self.shoot(ui.ctx());
        if let Some(capture) = &mut self.capture {
            capture.tick(ui.ctx(), frame.wgpu_render_state().map(|s| &s.device));
        }
        self.frames.end();
    }
}

pub struct Options {
    /// The dump's folder; the one browsed last if none is named.
    pub dir: Option<PathBuf>,
    /// Where indexes and the window's state are kept.
    pub cache: PathBuf,
    /// A file to open at once.
    pub open: Option<PathBuf>,
    /// An entry of it to pick.
    pub entry: Option<usize>,
    /// Texture databases open as thumbnails.
    pub thumbnails: bool,
    /// The channel a texture is shown by.
    pub channel: textures::Channel,
    /// Write a picture of the window here, then close it.
    pub screenshot: Option<PathBuf>,
    /// A region of the opened archive's world to show: x, y, radius.
    pub world: Option<[f32; 3]>,
    /// Steps the world view does once the region is loaded.
    pub smoke: Vec<String>,
    /// A folder of patch files to read once the world is open.
    pub patches: Option<PathBuf>,
    /// The theme by name (else the one remembered, else Sunset).
    pub theme: Option<String>,
    /// The window's size in points (else 1500 by 900).
    pub size: Option<[f32; 2]>,
}

/// The window's wgpu set-up: egui's own, with the device asked for the
/// features the 3D views use (`gpu::device::wanted_features`).
fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{WgpuSetup, WgpuSetupCreateNew, wgpu};
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.device_descriptor = Arc::new(|adapter| {
        let base = if adapter.get_info().backend == wgpu::Backend::Gl { wgpu::Limits::downlevel_webgl2_defaults() } else { wgpu::Limits::default() };
        let features = gpu::device::wanted_features(adapter);
        // Ray queries for the ray-traced shadows, where the adapter has
        // them (`gpu/raytrace.rs`).
        let rays = gpu::raytrace::wanted_features(adapter);
        // A part reads the frame's textures and the texture table of
        // every material's (`gpu/materials.rs`).
        let limits = gpu::device::with_table_limits(
            wgpu::Limits { max_texture_dimension_2d: gpu::LARGEST_SIDE, max_immediate_size: if features.contains(wgpu::Features::IMMEDIATES) { 128 } else { 0 }, ..base },
            &adapter.limits(),
        );
        wgpu::DeviceDescriptor {
            label: Some("vicegripz"),
            required_features: features | rays,
            required_limits: gpu::raytrace::with_limits(limits, adapter, rays),
            experimental_features: gpu::raytrace::experimental(rays),
            ..Default::default()
        }
    });
    let mut config = eframe::egui_wgpu::WgpuConfiguration { wgpu_setup: WgpuSetup::CreateNew(setup), ..Default::default() };
    if let Some(mode) = std::env::var("VG_PRESENT").ok().and_then(|name| present_mode(&name)) {
        config.surface.present_mode = mode;
    }
    if let Some(latency) = std::env::var("VG_LATENCY").ok().and_then(|n| n.parse().ok()) {
        config.surface.desired_maximum_frame_latency = Some(latency);
    }
    config
}

/// The present mode `VG_PRESENT` names, for measuring a frame's cost
/// without the display's refresh (`immediate`) or without waiting on it
/// (`mailbox`); else egui's own.
fn present_mode(name: &str) -> Option<eframe::egui_wgpu::wgpu::PresentMode> {
    use eframe::egui_wgpu::wgpu::PresentMode;
    match name {
        "immediate" => Some(PresentMode::AutoNoVsync),
        "mailbox" => Some(PresentMode::Mailbox),
        "fifo" => Some(PresentMode::Fifo),
        _ => None,
    }
}

/// Sets whether this frame's present waits for the compositor's next
/// frame (`third_party/egui-wgpu/PATCHES.md`). Waiting, as egui does on
/// every present, holds each frame for the compositor's next cycle after
/// its own work, which on Wayland adds most of a refresh to every frame.
/// So the window with focus does not wait, and one without focus waits on
/// every present: a minimised window has lost focus and gets no frame
/// callbacks, so it stops drawing until it is shown again, and a window
/// that is shown but not focused still draws at egui's own pace.
/// `VG_COMPOSITOR_WAIT=1` waits with focus too. Waiting only matters on
/// Wayland; elsewhere it costs nothing.
fn pace_present(ctx: &egui::Context) {
    static FOCUSED_EVERY: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    let focused_every = *FOCUSED_EVERY.get_or_init(|| std::env::var("VG_COMPOSITOR_WAIT").ok().and_then(|n| n.parse().ok()).unwrap_or(0));
    let focused = ctx.input(|i| i.viewport().focused).unwrap_or(true);
    eframe::egui_wgpu::winit::set_compositor_wait_every(if focused { focused_every } else { 1 });
}

pub fn run(options: Options) -> Result<()> {
    let started = std::time::Instant::now();
    if let Some(out) = &options.screenshot {
        vg_content::ensure_outside_repo(out)?;
    }
    let dir = options
        .dir
        .or_else(|| State::load(&options.cache).folder)
        .ok_or_else(|| anyhow!("name the dump's folder (it is remembered for the next time)"))?;
    let native = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("ViceGripz")
            .with_inner_size(options.size.unwrap_or([1500.0, 900.0])),
        // The 3D views draw into targets of their own (`gpu.rs`); the
        // device is asked for the features they use where it has them.
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: wgpu_options(),
        ..Default::default()
    };
    eframe::run_native(
        "vicegripz",
        native,
        Box::new(move |cc| {
            if let Some(state) = &cc.wgpu_render_state {
                gpu::device::install(state, &dir, &options.cache, started);
                gpu::raytrace::note_device(&state.device);
                world::set_texture_budget(&state.adapter.get_info());
                view_textures::set_native(state.device.features().contains(eframe::egui_wgpu::wgpu::Features::TEXTURE_COMPRESSION_BC));
            }
            let ctx = cc.egui_ctx.clone();
            let mut app = App::new(&dir, &options.cache, move || ctx.request_repaint());
            let theme = options.theme.as_deref().unwrap_or(&app.state.theme).to_owned();
            theme::apply(&cc.egui_ctx, theme::THEMES.iter().position(|t| t.name.eq_ignore_ascii_case(&theme) || t.name.replace(' ', "").eq_ignore_ascii_case(&theme)).unwrap_or(0));
            app.thumbnails = options.thumbnails;
            app.channel = options.channel;
            app.then_world = options.world;
            app.smoke = options.smoke;
            app.patches = options.patches;
            if let Some(file) = options.open {
                app.open(file);
            }
            if let Some(entry) = options.entry {
                app.select_entry(entry);
            }
            let shot = options.screenshot.map(|out| Shot {
                started: std::time::Instant::now(),
                out,
                frames: 0,
                asked: false,
                done: Arc::default(),
            });
            Ok(Box::new(Window { app, shot, frames: frames::Frames::new(), capture: capture::Capture::from_env(), snapping: None }))
        }),
    )
    .map_err(|e| anyhow!("the window could not be opened: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vg_content::synthetic;

    /// Draws frames without a window until the app has settled.
    fn frames(app: &mut App, ctx: &egui::Context) {
        let frame = |app: &mut App| {
            ctx.run_ui(egui::RawInput::default(), |ui| app.show(ui))
                .drop_without_applying_deltas();
        };
        for _ in 0..2000 {
            frame(app);
            if app.settled() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        frame(app);
        assert!(app.settled());
    }

    #[test]
    fn a_texture_file_opens_and_its_entry_becomes_a_picture() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("made-up.ttpf");
        let texture = synthetic::Texture {
            x: synthetic::record(32, 32, 1, 0, 28, 1),
            id: 7,
            parts: vec![((0..4096u32).map(|i| i as u8).collect(), true)],
        };
        std::fs::write(&path, synthetic::file(&[texture])).unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"hello").unwrap();

        let ctx = egui::Context::default();
        let cache = dir.path().join("cache");
        let mut app = App::new(dir.path(), &cache, || {});
        frames(&mut app, &ctx);
        app.open(path);
        app.select_entry(0);
        frames(&mut app, &ctx);
        let Content::Textures(view) = &app.content else {
            panic!("the file did not open: {}", app.status);
        };
        assert_eq!(view.selected, Some(0));
        assert!(view.has_picture());
        assert_eq!(app.status, "Every mip of this texture is read.");

        app.open(dir.path().join("notes.txt"));
        frames(&mut app, &ctx);
        assert!(matches!(&app.content, Content::Note(n) if n.contains("not a kind of file")));
        app.open(dir.path().join("missing.ttpf"));
        frames(&mut app, &ctx);
        assert!(matches!(&app.content, Content::Note(_)));
    }
}
