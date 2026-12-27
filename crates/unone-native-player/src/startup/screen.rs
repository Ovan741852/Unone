//! What the startup screen says and how it looks: the steps and the bar,
//! the project's colours and logo, the system fonts, and the screen as SVG.
use base64::Engine;
use resvg::usvg;
use std::{sync::Arc, thread::JoinHandle};
use unone_engine::{StartupTheme, hex_color};

use crate::R;

/// The Unone mark and wordmark, drawn with paths so no font is needed. The
/// Web player's index.html carries the same body.
pub(super) const DEFAULT_LOGO_BODY: &str = r##"<path d="M10 12v20a22 22 0 0 0 44 0V12" fill="none" stroke="currentColor" stroke-width="6" stroke-linecap="round"/><circle cx="32" cy="14" r="6" fill="#38bdf8"/><g fill="none" stroke="currentColor" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"><path d="M74 18v18a10 10 0 0 0 20 0V18"/><path d="M106 46V18l20 28V18"/><ellipse cx="148" cy="32" rx="10" ry="14"/><path d="M170 46V18l20 28V18"/><path d="M222 18h-20v28h20M202 32h16"/></g>"##;
const DEFAULT_LOGO_SIZE: (f64, f64) = (236., 64.);
const LABEL_FONTS: &str = "'Segoe UI', Roboto, 'Noto Sans', 'Helvetica Neue', Arial, sans-serif";
const ERROR_FONTS: &str = "Consolas, 'Cascadia Mono', 'Roboto Mono', 'DejaVu Sans Mono', Menlo, monospace";

// Each step's share of the bar. Shares are not time estimates: a step moves
// the bar only when it really progresses (package files count by bytes).
const STEPS: [(&str, &str, f64); 4] = [
    ("content", "Loading game content", 40.),
    ("game", "Starting game", 25.),
    ("renderer", "Preparing renderer", 25.),
    ("present", "Preparing first frame", 10.),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepState { Pending, Active, Done }

#[derive(Debug)]
struct Step { state: StepState, fraction: f64, detail: Option<String> }

/// What the screen says: the steps, the bar and any error.
#[derive(Debug)]
pub(super) struct Screen {
    steps: Vec<Step>,
    failed: bool,
    failed_step: Option<usize>,
    message: Option<String>,
}

impl Screen {
    pub(super) fn new() -> Self {
        Self { steps: STEPS.iter().map(|_| Step { state: StepState::Pending, fraction: 0., detail: None }).collect(), failed: false, failed_step: None, message: None }
    }
    /// The screen of a game that stopped after its first frame.
    pub(super) fn stopped(message: &str) -> Self {
        let mut screen = Self::new();
        for step in &mut screen.steps { step.state = StepState::Done; step.fraction = 1.; }
        screen.failed = true;
        screen.message = Some(message.to_owned());
        screen
    }
    /// A screen whose steps before `id` are done and `id` under way, as when
    /// the renderer step starts again after the GPU was lost.
    pub(super) fn resumed_at(id: &str) -> Self {
        let mut screen = Self::new();
        for (step, _, _) in &STEPS[..Self::index(id)] {
            screen.complete(step);
        }
        screen.start(id);
        screen
    }
    fn index(id: &str) -> usize {
        STEPS.iter().position(|step| step.0 == id).unwrap_or_else(|| panic!("unknown startup step {id}"))
    }
    pub(super) fn start(&mut self, id: &str) {
        let step = &mut self.steps[Self::index(id)];
        if !self.failed && step.state == StepState::Pending { step.state = StepState::Active; }
    }
    /// Counted work inside a step; the bar never moves backwards.
    pub(super) fn progress(&mut self, id: &str, fraction: f64, detail: Option<String>) {
        let step = &mut self.steps[Self::index(id)];
        if self.failed || step.state == StepState::Done || !fraction.is_finite() { return; }
        step.state = StepState::Active;
        step.fraction = step.fraction.max(fraction.clamp(0., 1.));
        step.detail = detail;
    }
    pub(super) fn complete(&mut self, id: &str) {
        let step = &mut self.steps[Self::index(id)];
        if self.failed { return; }
        step.state = StepState::Done;
        step.fraction = 1.;
        step.detail = None;
    }
    fn current(&self) -> Option<usize> {
        self.steps.iter().position(|step| step.state == StepState::Active)
            .or_else(|| self.steps.iter().position(|step| step.state == StepState::Pending))
    }
    /// A startup failure names the step it stopped in.
    pub(super) fn fail(&mut self, message: &str) {
        if !self.failed { self.failed_step = self.current(); }
        self.failed = true;
        self.message = Some(message.to_owned());
    }
    pub(super) fn failed(&self) -> bool { self.failed }
    pub(super) fn value(&self) -> f64 {
        let total: f64 = STEPS.iter().map(|step| step.2).sum();
        self.steps.iter().zip(STEPS).map(|(step, (_, _, weight))| weight * if step.state == StepState::Done { 1. } else { step.fraction }).sum::<f64>() / total
    }
    pub(super) fn label(&self) -> String {
        if self.failed {
            return match self.failed_step {
                Some(index) => { let label = STEPS[index].1; format!("Startup failed while {}{}", label[..1].to_lowercase(), &label[1..]) }
                None => "The game stopped".into(),
            };
        }
        match self.current() {
            Some(index) => match &self.steps[index].detail {
                Some(detail) => format!("{} {detail}", STEPS[index].1),
                None => format!("{}…", STEPS[index].1),
            },
            None => "Ready".into(),
        }
    }
    pub(super) fn message(&self) -> Option<&str> { self.message.as_deref() }
}

/// The project's colours and logo (presentation.json `startup`), or Unone's.
pub(super) struct Look {
    theme: StartupTheme,
    /// A data URI the screen's SVG embeds, and the logo's natural size.
    logo: String,
    size: (f64, f64),
    project_logo: bool,
}

impl Look {
    pub(super) fn unone() -> Self {
        Self::default_logo(unone_engine::STARTUP_DARK)
    }
    fn default_logo(theme: StartupTheme) -> Self {
        let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 236 64' width='236' height='64'>{}</svg>",
            DEFAULT_LOGO_BODY.replace("currentColor", &hex_color(theme.foreground)));
        Self { theme, logo: data_uri("image/svg+xml", svg.as_bytes()), size: DEFAULT_LOGO_SIZE, project_logo: false }
    }
    /// `file` reads a hash-verified package file by its package path.
    pub(super) fn load(presentation: Option<&[u8]>, file: impl FnMut(&str) -> R<Vec<u8>>) -> R<Self> {
        Self::from_presentation(&read_presentation(presentation)?, file)
    }
    pub(super) fn from_presentation(presentation: &serde_json::Value, mut file: impl FnMut(&str) -> R<Vec<u8>>) -> R<Self> {
        let startup = &presentation["startup"];
        let theme = StartupTheme::for_background(startup["background"].as_str())?;
        let Some(path) = startup["logo"].as_str() else { return Ok(Self::default_logo(theme)) };
        if !crate::safe_package_path(path) { return Err(format!("STARTUP_LOGO_PATH_INVALID: {path}")); }
        let bytes = file(&format!("content/{path}"))?;
        let extension = path.rsplit_once('.').map(|(_, extension)| extension.to_ascii_lowercase()).unwrap_or_default();
        let (logo, size) = if extension == "svg" {
            // The same static-SVG rules as UI images: no scripts, styles or outside resources.
            let options = usvg::Options::default();
            crate::ui::validate_svg(&bytes, &options).map_err(|e| format!("STARTUP_LOGO_INVALID: {path}: {e}"))?;
            let tree = usvg::Tree::from_data(&bytes, &options).map_err(|e| format!("STARTUP_LOGO_INVALID: {path}: {e}"))?;
            (data_uri("image/svg+xml", &bytes), (f64::from(tree.size().width()), f64::from(tree.size().height())))
        } else if matches!(extension.as_str(), "png" | "jpg" | "jpeg" | "webp") {
            let image = image::load_from_memory(&bytes).map_err(|e| format!("STARTUP_LOGO_INVALID: {path}: {e}"))?;
            let mut png = Vec::new();
            image.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).map_err(|e| format!("STARTUP_LOGO_INVALID: {path}: {e}"))?;
            (data_uri("image/png", &png), (f64::from(image.width()), f64::from(image.height())))
        } else {
            return Err(format!("STARTUP_LOGO_FORMAT_UNSUPPORTED: {path}"));
        };
        Ok(Self { theme, logo, size, project_logo: true })
    }
}

pub(super) fn read_presentation(bytes: Option<&[u8]>) -> R<serde_json::Value> {
    match bytes {
        Some(bytes) => serde_json::from_slice(bytes).map_err(|e| format!("NATIVE_PRESENTATION_INVALID: {e}")),
        None => Ok(serde_json::Value::Null),
    }
}

fn data_uri(kind: &str, bytes: &[u8]) -> String {
    format!("data:{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))
}

/// System fonts for the label and errors. They load on their own thread so
/// the first frames (logo and bar) need not wait for them.
pub(super) enum Fonts {
    Loading(JoinHandle<usvg::fontdb::Database>),
    Ready(Arc<usvg::fontdb::Database>),
}

impl Fonts {
    pub(super) fn load() -> Self {
        Self::Loading(std::thread::spawn(|| {
            let mut fonts = usvg::fontdb::Database::new();
            crate::system_fonts::load(&mut fonts);
            fonts
        }))
    }
    /// The fonts once loaded; `wait` blocks until they are (an error must be readable).
    pub(super) fn get(&mut self, wait: bool) -> Option<Arc<usvg::fontdb::Database>> {
        if let Self::Loading(handle) = self && !wait && !handle.is_finished() {
            return None;
        }
        if let Self::Loading(_) = self {
            let Self::Loading(handle) = std::mem::replace(self, Self::Ready(Arc::new(usvg::fontdb::Database::new()))) else { unreachable!() };
            // A loader thread that panicked leaves no system fonts: the screen still draws, without text.
            *self = Self::Ready(Arc::new(handle.join().unwrap_or_else(|_| usvg::fontdb::Database::new())));
        }
        match self { Self::Ready(fonts) => Some(fonts.clone()), Self::Loading(_) => None }
    }
}

/// The screen as SVG markup over a `width` x `height` pixel window.
pub(super) fn markup(screen: &Screen, look: &Look, width: u32, height: u32, scale: f64, fonts: Option<&usvg::Options<'_>>) -> R<String> {
    let theme = look.theme;
    let (view_width, view_height) = (f64::from(width) / scale, f64::from(height) / scale);
    // The Web page's layout, in CSS pixels: a centred column of logo, bar, label and error.
    let panel = (view_width - 32.).min(640.).max(1.);
    let (logo_width, logo_height) = {
        let (natural_width, natural_height) = look.size;
        let max_height = (view_height * 0.3).min(240.);
        if look.project_logo {
            let fit = (320f64.min(panel * 0.8) / natural_width).min(max_height / natural_height).min(1.);
            (natural_width * fit, natural_height * fit)
        } else {
            let width = 240f64.min(panel * 0.7);
            let height = (width * natural_height / natural_width).min(max_height);
            (height * natural_width / natural_height, height)
        }
    };
    let bar_width = 320f64.min(panel);
    let mut error_lines = Vec::new();
    if let (Some(message), Some(options)) = (screen.message(), fonts) {
        let mut measure = |text: &str| crate::ui::measure_text(options, text, ERROR_FONTS, 13., 400, 0.);
        error_lines = crate::ui::wrap_lines(message, panel - 31., true, &mut measure)?;
        let fits = ((view_height * 0.4 - 24.) / 19.5).floor().max(1.) as usize;
        if error_lines.len() > fits {
            error_lines.truncate(fits);
            if let Some(last) = error_lines.last_mut() { last.push('…'); }
        }
    }
    let error_height = if error_lines.is_empty() { 0. } else { 24. + 19.5 * error_lines.len() as f64 };
    let total = logo_height + 18. + 4. + 18. + 18.2 + if error_height > 0. { 18. + error_height } else { 0. };
    let mut y = ((view_height - total) / 2.).max(16.);
    let centre = view_width / 2.;
    let (fg, accent, error) = (hex_color(theme.foreground), hex_color(theme.accent), hex_color(theme.error));
    let mut svg = format!("<svg xmlns='http://www.w3.org/2000/svg' xmlns:xlink='http://www.w3.org/1999/xlink' width='{width}' height='{height}'><rect width='{width}' height='{height}' fill='{}'/><g transform='scale({scale})'>", hex_color(theme.background));
    svg += &format!("<image x='{}' y='{y}' width='{logo_width}' height='{logo_height}' preserveAspectRatio='xMidYMid meet' xlink:href='{}'/>", centre - logo_width / 2., look.logo);
    y += logo_height + 18.;
    let bar_x = centre - bar_width / 2.;
    svg += &format!("<rect x='{bar_x}' y='{y}' width='{bar_width}' height='4' rx='2' fill='{fg}' fill-opacity='0.2'/>");
    let filled = bar_width * screen.value();
    if filled > 0. {
        svg += &format!("<rect x='{bar_x}' y='{y}' width='{filled}' height='4' rx='2' fill='{}'/>", if screen.failed() { &error } else { &accent });
    }
    y += 4. + 18.;
    if fonts.is_some() {
        let (fill, opacity) = if screen.failed() { (&error, 1.) } else { (&fg, 0.75) };
        svg += &format!("<text x='{centre}' y='{}' text-anchor='middle' font-family=\"{LABEL_FONTS}\" font-size='13' fill='{fill}' fill-opacity='{opacity}'>{}</text>", y + 13., crate::ui::escape(&screen.label()));
    }
    y += 18.2;
    if !error_lines.is_empty() {
        y += 18.;
        let left = centre - panel / 2.;
        svg += &format!("<rect x='{left}' y='{y}' width='{panel}' height='{error_height}' rx='6' fill='{fg}' fill-opacity='0.08'/><rect x='{left}' y='{y}' width='3' height='{error_height}' fill='{error}'/>");
        for (line, text) in error_lines.iter().enumerate() {
            svg += &format!("<text x='{}' y='{}' xml:space='preserve' font-family=\"{ERROR_FONTS}\" font-size='13' fill='{fg}'>{}</text>", left + 17., y + 12. + 19.5 * line as f64 + 14., crate::ui::escape(text));
        }
    }
    svg += "</g></svg>";
    Ok(svg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_move_the_bar_forward_and_failures_name_their_step() {
        let mut screen = Screen::new();
        assert_eq!(screen.label(), "Loading game content…");
        screen.start("content");
        screen.progress("content", 0.5, Some("3/6".into()));
        assert_eq!(screen.label(), "Loading game content 3/6");
        assert!((screen.value() - 0.2).abs() < 1e-9);
        screen.progress("content", 0.25, None);
        assert!((screen.value() - 0.2).abs() < 1e-9, "a lower count never moves the bar back");
        screen.complete("content");
        screen.start("game");
        assert_eq!(screen.label(), "Starting game…");
        screen.fail("SCRIPT_FAILED: boom");
        assert_eq!(screen.label(), "Startup failed while starting game");
        assert_eq!(screen.message(), Some("SCRIPT_FAILED: boom"));
        screen.complete("game");
        assert!((screen.value() - 0.4).abs() < 1e-9, "nothing after a failure moves the bar");
        let stopped = Screen::stopped("TICK_FAILED: boom");
        assert_eq!((stopped.label().as_str(), stopped.value()), ("The game stopped", 1.));
    }

    #[test]
    fn the_unone_logo_matches_the_web_player_and_needs_no_font() {
        let page = include_str!("../../../../web/player/index.html");
        assert!(page.contains(DEFAULT_LOGO_BODY), "web/player/index.html and the native player draw the same Unone logo");
        assert!(!DEFAULT_LOGO_BODY.contains("<text"));
    }

    #[test]
    fn a_project_look_reads_its_theme_and_checks_its_logo() {
        let presentation = |startup: serde_json::Value| serde_json::to_vec(&serde_json::json!({ "startup": startup })).unwrap();
        let look = Look::load(None, |_| Err("no files".into())).unwrap();
        assert_eq!(look.theme, unone_engine::STARTUP_DARK);
        assert!(!look.project_logo);
        let mut png = Vec::new();
        image::RgbaImage::from_pixel(40, 20, image::Rgba([200, 30, 30, 255])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let look = Look::load(Some(&presentation(serde_json::json!({"logo": "brand/logo.png", "background": "#f4efe4"}))), |path| {
            assert_eq!(path, "content/brand/logo.png");
            Ok(png.clone())
        }).unwrap();
        assert!(look.project_logo && look.logo.starts_with("data:image/png;base64,"));
        assert_eq!(look.size, (40., 20.));
        assert!(look.theme.is_light());
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="30"><rect width="120" height="30"/></svg>"#;
        let look = Look::load(Some(&presentation(serde_json::json!({"logo": "logo.svg"}))), |_| Ok(svg.to_vec())).unwrap();
        assert_eq!(look.size, (120., 30.));
        for (startup, file, code) in [
            (serde_json::json!({"logo": "../logo.png"}), Vec::new(), "STARTUP_LOGO_PATH_INVALID"),
            (serde_json::json!({"logo": "logo.png"}), b"not a png".to_vec(), "STARTUP_LOGO_INVALID"),
            (serde_json::json!({"logo": "logo.svg"}), br#"<svg xmlns="http://www.w3.org/2000/svg"><style>rect{}</style></svg>"#.to_vec(), "STARTUP_LOGO_INVALID"),
            (serde_json::json!({"logo": "logo.gif"}), b"GIF89a".to_vec(), "STARTUP_LOGO_FORMAT_UNSUPPORTED"),
            (serde_json::json!({"background": "teal"}), Vec::new(), "STARTUP_BACKGROUND_INVALID"),
        ] {
            let error = Look::load(Some(&presentation(startup.clone())), |_| Ok(file.clone())).err().unwrap();
            assert!(error.contains(code), "{startup}: {error}");
        }
    }

    #[test]
    fn the_screen_rasterizes_its_logo_bar_label_and_error() {
        let mut fonts = Fonts::load();
        let fonts = fonts.get(true).unwrap();
        let mut options = usvg::Options::default();
        options.fontdb = fonts;
        let look = Look::unone();
        let mut screen = Screen::new();
        screen.start("content");
        screen.progress("content", 0.5, None);
        let pixels = |screen: &Screen| {
            let svg = markup(screen, &look, 640, 360, 1., Some(&options)).unwrap();
            let tree = usvg::Tree::from_str(&svg, &options).unwrap();
            let mut pixmap = resvg::tiny_skia::Pixmap::new(640, 360).unwrap();
            resvg::render(&tree, resvg::tiny_skia::Transform::identity(), &mut pixmap.as_mut());
            pixmap
        };
        let at = |pixmap: &resvg::tiny_skia::Pixmap, x: u32, y: u32| { let p = pixmap.pixel(x, y).unwrap(); [p.red(), p.green(), p.blue()] };
        let loading = pixels(&screen);
        assert_eq!(at(&loading, 5, 5), unone_engine::STARTUP_DARK.background);
        // The logo is 240 wide and centred; the 320-wide bar below it is a fifth
        // full (half of the 40% content step), in the accent colour.
        let logo_height = 240. * 64. / 236.;
        let bar_top = (360. - (logo_height + 18. + 4. + 18. + 18.2)) / 2. + logo_height + 18.;
        let bar_y = (bar_top + 2.) as u32;
        assert_eq!(at(&loading, 200, bar_y), unone_engine::STARTUP_DARK.accent);
        assert_ne!(at(&loading, 400, bar_y), unone_engine::STARTUP_DARK.accent);
        // The mark's left stroke runs down logo x = 10 from y = 12 to 32.
        let scale = 240. / 236.;
        assert_eq!(at(&loading, (200. + 10. * scale) as u32, (bar_top - 18. - logo_height + 22. * scale) as u32), unone_engine::STARTUP_DARK.foreground, "the logo is drawn");
        let label_row = (bar_y + 14..bar_y + 34).any(|y| (250..390).any(|x| at(&loading, x, y) != unone_engine::STARTUP_DARK.background));
        assert!(label_row, "the label is drawn with a system font");
        screen.fail("NATIVE_HASH_MISMATCH: content/project.json");
        let failed = pixels(&screen);
        assert!((0..360).any(|y| at(&failed, 17, y) == unone_engine::STARTUP_DARK.error), "the error box has its red edge");
        assert!((0..360).any(|y| (100..300).any(|x| at(&failed, x, y) == unone_engine::STARTUP_DARK.error)), "the failed bar and label turn red");
    }
}
