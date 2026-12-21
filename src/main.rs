mod arrangement;
mod confirm;
mod display;

use cosmic::app::{Core, Task};
use cosmic::iced::{Length, window};
use cosmic::surface::{
    self,
    action::{app_popup, destroy_popup},
};
use cosmic::widget::{self, container, icon, text};
use cosmic::{Application, Element};
use display::{Change, Display, Mode};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

const ID: &str = "io.github.trickstersam.CosmicDisplayChooser";
const ORIENTATIONS: [&str; 8] = [
    "Landscape",
    "Portrait right",
    "Upside down",
    "Portrait left",
    "Flipped",
    "Flipped right",
    "Flipped upside down",
    "Flipped left",
];
const VRR: [&str; 3] = ["Off", "Automatic", "On"];
const SCALES: [u16; 14] = [
    50, 75, 100, 125, 150, 175, 200, 225, 250, 275, 300, 325, 350, 400,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Display,
    Resolution,
    RefreshRate,
    Vrr,
    Scale,
    Orientation,
    Mirror,
    Location,
}

#[derive(Clone, Debug)]
enum MirrorChoice {
    Dont,
    Project(String),
    Mirror(String),
}

type GuardInput = Arc<Mutex<ChildStdin>>;
type GuardChild = Arc<Mutex<Option<Child>>>;

#[derive(Clone, Debug)]
enum Message {
    TogglePopup,
    Closed(window::Id),
    Loaded(Result<Vec<Display>, String>),
    ToggleSection(Section),
    Display(usize),
    Resolution(usize),
    RefreshRate(usize),
    Scale(u16),
    ScaleInput(String),
    CommitScale(String),
    Orientation(usize),
    Vrr(usize),
    Mirror(MirrorChoice),
    Position(usize, i32, i32),
    Started(Result<(GuardInput, GuardChild), String>),
    Finished(Result<bool, String>),
    Reload,
    Settings,
}

struct App {
    core: Core,
    popup: Option<window::Id>,
    displays: Vec<Display>,
    selected: usize,
    section: Option<Section>,
    mode: Option<Mode>,
    scale: f64,
    x: i32,
    y: i32,
    scale_input: String,
    orientation: usize,
    vrr: Option<usize>,
    mirror: Option<String>,
    error: Option<String>,
    status: Option<String>,
    busy: bool,
    loading: bool,
    guard: Option<GuardInput>,
}

impl App {
    fn select_display(&mut self, index: usize) {
        let Some(display) = self.displays.get(index) else {
            return;
        };
        self.selected = index;
        self.mode = display
            .current
            .clone()
            .or_else(|| display.modes.first().cloned());
        self.scale = display.scale;
        self.x = display.x;
        self.y = display.y;
        self.scale_input = format!("{:.1}", display.scale * 100.0);
        self.orientation = usize::from(display.transform);
        self.vrr = display.vrr.map(usize::from);
        self.mirror = display.mirror.clone();
    }

    fn resolutions(&self) -> Vec<(u32, u32)> {
        let mut resolutions = Vec::new();
        if let Some(display) = self.displays.get(self.selected) {
            for mode in &display.modes {
                let size = (mode.width, mode.height);
                if !resolutions.contains(&size) {
                    resolutions.push(size);
                }
            }
        }
        resolutions
    }

    fn rates(&self) -> Vec<Mode> {
        match (self.displays.get(self.selected), &self.mode) {
            (Some(display), Some(selected)) => display
                .modes
                .iter()
                .filter(|m| m.width == selected.width && m.height == selected.height)
                .cloned()
                .collect(),
            _ => Vec::new(),
        }
    }

    fn multiple_displays(&self) -> bool {
        self.displays.len() > 1
    }

    fn mirror_change(&self, choice: MirrorChoice) -> Result<Option<Change>, String> {
        let selected = self.displays.get(self.selected).ok_or("Select a display")?;
        let projected = self
            .displays
            .iter()
            .find(|d| d.mirror.as_deref() == Some(&selected.name));
        let (target, source) = match choice {
            MirrorChoice::Dont => {
                if selected.mirror.is_some() {
                    (selected, None)
                } else if let Some(target) = projected {
                    (target, None)
                } else {
                    return Ok(None);
                }
            }
            MirrorChoice::Project(name) => {
                if !selected.enabled || selected.mirror.is_some() {
                    return Err("Stop mirroring this display before projecting it".into());
                }
                let target = self
                    .displays
                    .iter()
                    .find(|d| d.name == name && d.enabled)
                    .ok_or("The target display is no longer available")?;
                if target.name == selected.name {
                    return Err("A display cannot project to itself".into());
                }
                if self
                    .displays
                    .iter()
                    .any(|d| d.mirror.as_deref() == Some(&target.name))
                {
                    return Err("Stop projecting the target display before mirroring it".into());
                }
                (target, Some(selected.name.clone()))
            }
            MirrorChoice::Mirror(name) => {
                if projected.is_some() {
                    return Err("Stop projecting this display before mirroring it".into());
                }
                if !selected.enabled
                    || !self.displays.iter().any(|d| {
                        d.name == name && d.enabled && d.mirror.is_none() && d.name != selected.name
                    })
                {
                    return Err("The mirror source is no longer available".into());
                }
                (selected, Some(name))
            }
        };
        if target.mirror == source {
            return Ok(None);
        }
        Ok(Some(Change {
            name: target.name.clone(),
            mode: target
                .current
                .clone()
                .ok_or("The display mode is unavailable")?,
            scale: target.scale,
            x: target.x,
            y: target.y,
            transform: target.transform,
            vrr: if target.vrr_supported {
                target.vrr
            } else {
                None
            },
            mirror: source,
        }))
    }

    fn change(&self) -> Result<Change, String> {
        let display = self.displays.get(self.selected).ok_or("Select a display")?;
        Ok(Change {
            name: display.name.clone(),
            mode: self.mode.clone().ok_or("No display mode is available")?,
            scale: self.scale,
            x: self.x,
            y: self.y,
            transform: self
                .orientation
                .try_into()
                .map_err(|_| "Invalid orientation")?,
            vrr: if display.vrr_supported {
                self.vrr.map(|v| v as u8)
            } else {
                None
            },
            mirror: self.mirror.clone(),
        })
    }

    fn reload(&mut self) -> Task<Message> {
        self.busy = true;
        self.loading = true;
        Task::perform(display::list(), |result| {
            cosmic::Action::App(Message::Loaded(result))
        })
    }

    fn apply_change(&mut self) -> Task<Message> {
        let change = match self.change() {
            Ok(change) => change,
            Err(error) => {
                self.error = Some(error);
                return Task::none();
            }
        };
        self.error = None;
        self.start_change(change)
    }

    fn start_change(&mut self, change: Change) -> Task<Message> {
        self.status = Some("Updating display...".into());
        self.busy = true;
        let task = Task::perform(
            async move {
                tokio::task::spawn_blocking(move || start_guard(change))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r)
            },
            |result| cosmic::Action::App(Message::Started(result)),
        );
        if let Some(id) = self.popup.take() {
            surface::surface_task(destroy_popup(id)).chain(task)
        } else {
            task
        }
    }
}

impl Application for App {
    type Executor = cosmic::SingleThreadExecutor;
    type Flags = ();
    type Message = Message;
    const APP_ID: &'static str = ID;

    fn core(&self) -> &Core {
        &self.core
    }
    fn core_mut(&mut self) -> &mut Core {
        &mut self.core
    }

    fn init(core: Core, _: ()) -> (Self, Task<Message>) {
        (
            Self {
                core,
                popup: None,
                displays: Vec::new(),
                selected: 0,
                section: None,
                mode: None,
                scale: 1.0,
                x: 0,
                y: 0,
                scale_input: String::new(),
                orientation: 0,
                vrr: None,
                mirror: None,
                error: None,
                status: None,
                busy: false,
                loading: false,
                guard: None,
            },
            Task::none(),
        )
    }

    fn on_close_requested(&self, id: window::Id) -> Option<Message> {
        Some(Message::Closed(id))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::TogglePopup => {
                if self.guard.is_some() {
                    return Task::none();
                }
                if let Some(id) = self.popup.take() {
                    return surface::surface_task(destroy_popup(id));
                }
                let load = if !self.busy && self.guard.is_none() {
                    self.reload()
                } else {
                    Task::none()
                };
                let popup = surface::surface_task(app_popup(
                    |_| Default::default(),
                    |app: &mut App| {
                        let id = window::Id::unique();
                        app.popup = Some(id);
                        app.core.applet.get_popup_settings(
                            app.core.main_window_id().unwrap(),
                            id,
                            Some((1, 1)),
                            None,
                            None,
                        )
                    },
                    None,
                ));
                return Task::batch([load, popup]);
            }
            Message::Closed(id) => {
                if self.popup == Some(id) {
                    self.popup = None;
                }
            }
            Message::Loaded(result) => {
                self.loading = false;
                self.busy = self.guard.is_some();
                match result {
                    Ok(displays) => {
                        let name = self.displays.get(self.selected).map(|d| d.name.clone());
                        self.displays = displays;
                        let index = name
                            .and_then(|name| self.displays.iter().position(|d| d.name == name))
                            .unwrap_or(0);
                        self.select_display(index);
                        if self.displays.is_empty() {
                            self.error = Some("No displays found".into());
                        }
                    }
                    Err(error) => {
                        self.displays.clear();
                        self.mode = None;
                        self.error = Some(error);
                    }
                }
            }
            Message::ToggleSection(section) => {
                self.section = if self.section == Some(section) {
                    None
                } else {
                    Some(section)
                };
            }
            Message::Display(i) if !self.busy => self.select_display(i),
            Message::Resolution(i) if !self.busy => {
                if let Some(&(w, h)) = self.resolutions().get(i) {
                    if self
                        .mode
                        .as_ref()
                        .is_some_and(|m| (m.width, m.height) == (w, h))
                    {
                        return Task::none();
                    }
                    let old_refresh = self.mode.as_ref().map(|m| m.refresh);
                    if let Some(d) = self.displays.get(self.selected) {
                        self.mode = d
                            .modes
                            .iter()
                            .find(|m| {
                                m.width == w && m.height == h && Some(m.refresh) == old_refresh
                            })
                            .or_else(|| d.modes.iter().find(|m| m.width == w && m.height == h))
                            .cloned();
                    }
                    return self.apply_change();
                }
            }
            Message::RefreshRate(i) if !self.busy => {
                if let Some(mode) = self.rates().get(i).cloned()
                    && self.mode.as_ref() != Some(&mode)
                {
                    self.mode = Some(mode);
                    return self.apply_change();
                }
            }
            Message::Scale(value) if !self.busy => {
                let scale = f64::from(value) / 100.0;
                if self.scale != scale {
                    self.scale = scale;
                    self.scale_input = value.to_string();
                    return self.apply_change();
                }
            }
            Message::ScaleInput(value) if !self.busy => self.scale_input = value,
            Message::CommitScale(value) if !self.busy => match value.trim().parse::<f64>() {
                Ok(value) if value.is_finite() && (50.0..=400.0).contains(&value) => {
                    let scale = value / 100.0;
                    if self.scale != scale {
                        self.scale = scale;
                        return self.apply_change();
                    }
                }
                _ => self.error = Some("Scale must be between 50% and 400%".into()),
            },
            Message::Orientation(i)
                if !self.busy && i < ORIENTATIONS.len() && self.orientation != i =>
            {
                self.orientation = i;
                return self.apply_change();
            }
            Message::Vrr(i) if !self.busy && i < VRR.len() && self.vrr != Some(i) => {
                self.vrr = Some(i);
                return self.apply_change();
            }
            Message::Mirror(choice) if !self.busy && self.multiple_displays() => {
                match self.mirror_change(choice) {
                    Ok(Some(change)) => {
                        self.error = None;
                        return self.start_change(change);
                    }
                    Ok(None) => {}
                    Err(error) => self.error = Some(error),
                }
            }
            Message::Position(index, x, y) if !self.busy && self.multiple_displays() => {
                if let Some(display) = self.displays.get(index)
                    && display.enabled
                    && display.mirror.is_none()
                    && (display.x != x || display.y != y)
                {
                    self.select_display(index);
                    self.x = x;
                    self.y = y;
                    return self.apply_change();
                }
            }
            Message::Started(result) => match result {
                Ok((input, child)) => {
                    self.guard = Some(input);
                    self.status = Some("Confirm the display settings in the dialog.".into());
                    let wait = Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                let child = child
                                    .lock()
                                    .map_err(|e| e.to_string())?
                                    .take()
                                    .ok_or("Missing display guard")?;
                                let output = child.wait_with_output().map_err(|e| e.to_string())?;
                                match output.status.code() {
                                    Some(0) => Ok(true),
                                    Some(2) => Ok(false),
                                    _ => Err(format!(
                                        "Display confirmation failed: {}",
                                        String::from_utf8_lossy(&output.stderr).trim()
                                    )),
                                }
                            })
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r)
                        },
                        |result| cosmic::Action::App(Message::Finished(result)),
                    );
                    return Task::batch([wait, self.reload()]);
                }
                Err(error) => {
                    self.busy = false;
                    self.status = None;
                    self.error = Some(error);
                    return self.reload();
                }
            },
            Message::Finished(result) => {
                self.guard = None;
                self.busy = self.loading;
                match result {
                    Ok(true) => {
                        self.status = None;
                    }
                    Ok(false) => {
                        self.status = Some("Previous display settings restored.".into());
                        return self.reload();
                    }
                    Err(error) => {
                        self.status = None;
                        self.error = Some(error);
                        return self.reload();
                    }
                }
            }
            Message::Reload if !self.busy => {
                self.error = None;
                return self.reload();
            }
            Message::Settings => {
                if let Err(error) = Command::new("cosmic-settings").arg("displays").spawn() {
                    self.error = Some(format!("Could not open Display Settings: {error}"));
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        self.core
            .applet
            .autosize_window(
                self.core
                    .applet
                    .icon_button("video-display-symbolic")
                    .on_press(Message::TogglePopup),
            )
            .into()
    }

    fn view_window(&self, _id: window::Id) -> Element<'_, Message> {
        let spacing = cosmic::theme::active().cosmic().spacing;
        let mut content = widget::column::with_capacity(16).width(360).padding([8, 0]);
        if let Some(error) = &self.error {
            content = content.push(cosmic::applet::padded_control(text::body(format!(
                "Error: {error}"
            ))));
        }
        if let Some(status) = &self.status {
            content = content.push(cosmic::applet::padded_control(text::caption(status)));
        }
        if let Some(display) = self.displays.get(self.selected) {
            let names = self
                .displays
                .iter()
                .enumerate()
                .map(|(i, d)| {
                    let name = if self.multiple_displays() {
                        format!("{} · {}", i + 1, d.description)
                    } else {
                        d.description.clone()
                    };
                    (name, Message::Display(i))
                })
                .collect();
            let resolutions = self.resolutions();
            let resolution_options = resolutions
                .iter()
                .enumerate()
                .map(|(i, (w, h))| (format!("{w} × {h}"), Message::Resolution(i)))
                .collect();
            let resolution = self
                .mode
                .as_ref()
                .map(|m| format!("{} × {}", m.width, m.height))
                .unwrap_or_else(|| "Unavailable".into());
            let rates = self.rates();
            let rate_options = rates
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    (
                        format!("{:.3} Hz", m.refresh as f64 / 1000.0),
                        Message::RefreshRate(i),
                    )
                })
                .collect();
            let rate = self
                .mode
                .as_ref()
                .map(|m| format!("{:.3} Hz", m.refresh as f64 / 1000.0))
                .unwrap_or_else(|| "Unavailable".into());
            let mut mirror_options =
                vec![("Don't mirror".into(), Message::Mirror(MirrorChoice::Dont))];
            mirror_options.extend(
                self.displays
                    .iter()
                    .filter(|other| other.enabled && other.name != display.name)
                    .map(|other| {
                        (
                            format!("Project to {}", other.name),
                            Message::Mirror(MirrorChoice::Project(other.name.clone())),
                        )
                    }),
            );
            mirror_options.extend(
                self.displays
                    .iter()
                    .filter(|other| other.enabled && other.name != display.name)
                    .map(|other| {
                        (
                            format!("Mirror {}", other.name),
                            Message::Mirror(MirrorChoice::Mirror(other.name.clone())),
                        )
                    }),
            );
            let mirror = self
                .mirror
                .as_ref()
                .map(|name| format!("Mirror {name}"))
                .or_else(|| {
                    self.displays
                        .iter()
                        .find(|other| other.mirror.as_deref() == Some(&display.name))
                        .map(|other| format!("Project to {}", other.name))
                })
                .unwrap_or_else(|| "Don't mirror".into());
            let vrr = if display.vrr_supported {
                self.vrr
                    .and_then(|i| VRR.get(i))
                    .copied()
                    .unwrap_or("Unavailable")
            } else {
                "Not supported"
            };
            let vrr_options = if display.vrr_supported {
                VRR.iter()
                    .enumerate()
                    .map(|(i, s)| (s.to_string(), Message::Vrr(i)))
                    .collect()
            } else {
                Vec::new()
            };
            let scale_options = SCALES
                .iter()
                .map(|&s| (format!("{s}%"), Message::Scale(s)))
                .collect();
            let orientation_options = ORIENTATIONS
                .iter()
                .enumerate()
                .map(|(i, s)| (s.to_string(), Message::Orientation(i)))
                .collect();
            let orientation = ORIENTATIONS
                .get(self.orientation)
                .copied()
                .unwrap_or("Unavailable");
            let scale_input = widget::column::with_capacity(2)
                .push(text::caption("Custom scale (%): press Enter"))
                .push(
                    widget::text_input("100", &self.scale_input)
                        .on_input(Message::ScaleInput)
                        .on_submit(Message::CommitScale),
                );
            let enabled = !self.busy;
            content = content
                .push(revealer(
                    self.section,
                    Section::Display,
                    "Display",
                    display.description.clone(),
                    names,
                    None,
                    enabled,
                ))
                .push(revealer(
                    self.section,
                    Section::Resolution,
                    "Resolution",
                    resolution,
                    resolution_options,
                    None,
                    enabled,
                ))
                .push(revealer(
                    self.section,
                    Section::RefreshRate,
                    "Refresh rate",
                    rate,
                    rate_options,
                    None,
                    enabled,
                ))
                .push(revealer(
                    self.section,
                    Section::Vrr,
                    "Variable refresh rate",
                    vrr.into(),
                    vrr_options,
                    None,
                    enabled,
                ))
                .push(revealer(
                    self.section,
                    Section::Scale,
                    "Scale",
                    format!("{:.1}%", self.scale * 100.0),
                    scale_options,
                    Some(scale_input.into()),
                    enabled,
                ))
                .push(revealer(
                    self.section,
                    Section::Orientation,
                    "Orientation",
                    orientation.into(),
                    orientation_options,
                    None,
                    enabled,
                ));
            if self.multiple_displays() {
                content = content.push(revealer(
                    self.section,
                    Section::Mirror,
                    "Mirroring",
                    mirror,
                    mirror_options,
                    None,
                    enabled,
                ));
                let arrangement = widget::canvas(arrangement::Arrangement {
                    displays: &self.displays,
                    selected: self.selected,
                    enabled,
                })
                .width(Length::Fill)
                .height(160);
                content = content.push(revealer(
                    self.section,
                    Section::Location,
                    "Display arrangement",
                    "Drag displays to rearrange them".into(),
                    Vec::new(),
                    Some(arrangement.into()),
                    enabled,
                ));
            }
        }
        content = content.push(
            cosmic::applet::padded_control(widget::divider::horizontal::default())
                .padding([spacing.space_xxs, spacing.space_s]),
        );
        let mut refresh = cosmic::applet::menu_button(text::body("Refresh displays"));
        if !self.busy {
            refresh = refresh.on_press(Message::Reload);
        }
        content = content.push(refresh).push(
            cosmic::applet::menu_button(text::body("Display Settings")).on_press(Message::Settings),
        );
        self.core
            .applet
            .popup_container(
                container(widget::scrollable(content).height(Length::Shrink)).max_height(560.0),
            )
            .into()
    }

    fn style(&self) -> Option<cosmic::iced::theme::Style> {
        Some(cosmic::applet::style())
    }
}

fn revealer<'a>(
    open: Option<Section>,
    section: Section,
    title: &'static str,
    selected: String,
    options: Vec<(String, Message)>,
    extra: Option<Element<'a, Message>>,
    enabled: bool,
) -> Element<'a, Message> {
    let expanded = open == Some(section);
    let head = widget::row::with_capacity(2)
        .push(
            widget::column::with_capacity(2)
                .push(text::body(title).width(Length::Fill))
                .push(text::caption(selected))
                .width(Length::Fill),
        )
        .push(
            container(
                icon::from_name(if expanded {
                    "go-up-symbolic"
                } else {
                    "go-down-symbolic"
                })
                .size(16)
                .symbolic(true),
            )
            .center(Length::Fixed(24.0)),
        )
        .align_y(cosmic::iced::Alignment::Center);
    let mut column = widget::column::with_capacity(2)
        .push(cosmic::applet::menu_button(head).on_press(Message::ToggleSection(section)));
    if expanded {
        let mut choices =
            widget::column::with_capacity(options.len() + usize::from(extra.is_some()));
        for (label, message) in options {
            let mut button = cosmic::applet::menu_button(text::body(label)).padding([8, 48]);
            if enabled {
                button = button.on_press(message);
            }
            choices = choices.push(button);
        }
        if let Some(extra) = extra {
            choices = choices.push(container(extra).padding([8, 48]).width(Length::Fill));
        }
        column = column
            .push(container(widget::scrollable(choices).height(Length::Shrink)).max_height(240.0));
    }
    column.into()
}

fn start_guard(change: Change) -> Result<(GuardInput, GuardChild), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let mut child = Command::new(exe)
        .arg("--guard")
        .env_remove("WAYLAND_SOCKET")
        .env_remove("X_PRIVILEGED_WAYLAND_SOCKET")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not start display guard: {e}"))?;
    let mut input = child
        .stdin
        .take()
        .ok_or("Display guard stdin unavailable")?;
    serde_json::to_writer(&mut input, &change).map_err(|e| e.to_string())?;
    writeln!(input)
        .and_then(|()| input.flush())
        .map_err(|e| e.to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or("Display guard stdout unavailable")?;
    let mut line = String::new();
    BufReader::new(stdout)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    if line.trim() != "READY" {
        drop(input);
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        return Err(format!(
            "Could not apply display settings: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok((
        Arc::new(Mutex::new(input)),
        Arc::new(Mutex::new(Some(child))),
    ))
}

fn guard() -> Result<bool, String> {
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    let change: Change = serde_json::from_str(&line).map_err(|e| e.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let changed_name = change.name.clone();
    let original = runtime.block_on(display::try_change(change))?;
    let mut dialog = match Command::new(exe)
        .arg("--confirm")
        .env_remove("WAYLAND_SOCKET")
        .env_remove("X_PRIVILEGED_WAYLAND_SOCKET")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
    {
        Ok(dialog) => dialog,
        Err(error) => {
            return match runtime.block_on(display::restore(&original, &changed_name)) {
                Ok(()) => Err(format!(
                    "Could not open confirmation: {error}; previous settings restored"
                )),
                Err(restore_error) => Err(format!(
                    "Could not open confirmation: {error}; restore failed: {restore_error}"
                )),
            };
        }
    };
    if let Err(error) =
        writeln!(std::io::stdout(), "READY").and_then(|()| std::io::stdout().flush())
    {
        if let Err(close_error) = dialog.kill().and_then(|()| dialog.wait().map(|_| ())) {
            eprintln!("Could not close confirmation window: {close_error}");
        }
        return match runtime.block_on(display::restore(&original, &changed_name)) {
            Ok(()) => Err(format!(
                "Display guard lost its connection: {error}; previous settings restored"
            )),
            Err(restore_error) => Err(format!(
                "Display guard lost its connection: {error}; restore failed: {restore_error}"
            )),
        };
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut response = String::new();
        let _ = std::io::stdin().read_line(&mut response);
        let _ = tx.send(());
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut dialog_error = None;
    let keep = loop {
        let status = match dialog.try_wait() {
            Ok(status) => status,
            Err(error) => {
                dialog_error = Some(format!("Could not monitor confirmation: {error}"));
                break false;
            }
        };
        let parent_gone = !matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty));
        if let Some(keep) = confirmation_decision(
            status.as_ref().map(|status| status.code()),
            parent_gone,
            std::time::Instant::now() >= deadline,
        ) {
            if let Some(status) = status
                && !keep
                && status.code() != Some(2)
            {
                dialog_error = Some(format!("Confirmation window exited unexpectedly: {status}"));
            }
            break keep;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    match dialog.try_wait() {
        Ok(None) => {
            if let Err(error) = dialog.kill().and_then(|()| dialog.wait().map(|_| ())) {
                dialog_error = Some(format!("Could not close confirmation window: {error}"));
            }
        }
        Ok(Some(_)) => {}
        Err(error) => dialog_error = Some(format!("Could not monitor confirmation: {error}")),
    }
    if !keep {
        runtime.block_on(display::restore(&original, &changed_name))?;
    }
    if let Some(error) = dialog_error {
        return Err(error);
    }
    Ok(keep)
}

fn confirmation_decision(
    exit_code: Option<Option<i32>>,
    parent_gone: bool,
    timed_out: bool,
) -> Option<bool> {
    if parent_gone || timed_out {
        Some(false)
    } else {
        exit_code.map(|code| code == Some(0))
    }
}

fn main() -> cosmic::iced::Result {
    match std::env::args().nth(1).as_deref() {
        Some("--guard") => match guard() {
            Ok(true) => std::process::exit(0),
            Ok(false) => std::process::exit(2),
            Err(error) => {
                eprintln!("{error}");
                std::process::exit(1);
            }
        },
        Some("--confirm") => {
            confirm::run()?;
            std::process::exit(2);
        }
        _ => cosmic::applet::run::<App>(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_app() -> App {
        let (mut app, _) = App::init(Core::default(), ());
        app.displays = vec![Display {
            name: "DP-1".into(),
            description: "Test display".into(),
            enabled: true,
            mirror: None,
            modes: vec![
                Mode {
                    width: 1920,
                    height: 1080,
                    refresh: 60000,
                },
                Mode {
                    width: 1920,
                    height: 1080,
                    refresh: 50000,
                },
                Mode {
                    width: 1280,
                    height: 720,
                    refresh: 60000,
                },
            ],
            current: Some(Mode {
                width: 1920,
                height: 1080,
                refresh: 60000,
            }),
            scale: 1.0,
            x: 0,
            y: 0,
            transform: 0,
            vrr: Some(0),
            vrr_supported: true,
        }];
        app.select_display(0);
        app
    }

    #[test]
    fn choosing_settings_starts_application_immediately() {
        let mut app = make_app();
        let _ = app.update(Message::Resolution(1));
        assert!(app.busy);
        assert_eq!(app.mode.as_ref().unwrap().width, 1280);

        let mut app = make_app();
        let _ = app.update(Message::RefreshRate(1));
        assert!(app.busy);
        assert_eq!(app.mode.as_ref().unwrap().refresh, 50000);

        let mut app = make_app();
        let _ = app.update(Message::Vrr(1));
        assert!(app.busy);
        assert_eq!(app.vrr, Some(1));

        for choice in [Message::Scale(125), Message::Orientation(1)] {
            let mut app = make_app();
            let _ = app.update(choice);
            assert!(app.busy);
        }
    }

    #[test]
    fn current_choice_and_uncommitted_input_do_not_apply() {
        let mut app = make_app();
        let _ = app.update(Message::Resolution(0));
        let _ = app.update(Message::ScaleInput("125".into()));
        assert!(!app.busy);
        assert_eq!(app.scale, 1.0);
        let _ = app.update(Message::CommitScale("125".into()));
        assert!(app.busy);
        assert_eq!(app.scale, 1.25);
    }

    #[test]
    fn arrangement_is_contextual_and_applies_to_the_dragged_display() {
        let mut app = make_app();
        assert!(!app.multiple_displays());
        let _ = app.update(Message::Position(0, -120, 0));
        assert!(!app.busy);
        let mut second = app.displays[0].clone();
        second.name = "DP-2".into();
        second.x = 1920;
        app.displays.push(second);
        assert!(app.multiple_displays());
        let _ = app.update(Message::Position(1, -1920, 0));
        assert!(app.busy);
        assert_eq!(app.selected, 1);
        assert_eq!(app.x, -1920);
    }

    #[test]
    fn expanding_sections_and_switching_displays_do_not_change_settings() {
        let mut app = make_app();
        let mut second = app.displays[0].clone();
        second.name = "DP-2".into();
        app.displays.push(second);
        let _ = app.update(Message::ToggleSection(Section::Display));
        assert_eq!(app.section, Some(Section::Display));
        let _ = app.update(Message::Display(1));
        assert_eq!(app.selected, 1);
        assert!(!app.busy);
        let _ = app.update(Message::ToggleSection(Section::Display));
        assert_eq!(app.section, None);
        let change = app
            .mirror_change(MirrorChoice::Mirror("DP-1".into()))
            .unwrap()
            .unwrap();
        assert_eq!(change.name, "DP-2");
        assert_eq!(change.mirror.as_deref(), Some("DP-1"));
        let _ = app.update(Message::Mirror(MirrorChoice::Mirror("DP-1".into())));
        assert!(app.busy);
    }

    #[test]
    fn project_and_stop_mirroring_target_the_other_display() {
        let mut app = make_app();
        let mut second = app.displays[0].clone();
        second.name = "DP-2".into();
        app.displays.push(second);
        let change = app
            .mirror_change(MirrorChoice::Project("DP-2".into()))
            .unwrap()
            .unwrap();
        assert_eq!(change.name, "DP-2");
        assert_eq!(change.mirror.as_deref(), Some("DP-1"));
        app.displays[1].mirror = Some("DP-1".into());
        let change = app.mirror_change(MirrorChoice::Dont).unwrap().unwrap();
        assert_eq!(change.name, "DP-2");
        assert!(change.mirror.is_none());
        app.select_display(1);
        let change = app.mirror_change(MirrorChoice::Dont).unwrap().unwrap();
        assert_eq!(change.name, "DP-2");
        assert!(change.mirror.is_none());
        assert!(
            app.mirror_change(MirrorChoice::Project("DP-1".into()))
                .is_err()
        );
    }

    #[test]
    fn confirmation_requires_explicit_keep_before_timeout() {
        assert_eq!(confirmation_decision(None, false, false), None);
        assert_eq!(
            confirmation_decision(Some(Some(0)), false, false),
            Some(true)
        );
        assert_eq!(
            confirmation_decision(Some(Some(2)), false, false),
            Some(false)
        );
        assert_eq!(confirmation_decision(Some(None), false, false), Some(false));
        assert_eq!(confirmation_decision(None, false, true), Some(false));
        assert_eq!(
            confirmation_decision(Some(Some(0)), true, false),
            Some(false)
        );
    }

    #[test]
    fn finishing_confirmation_does_not_unlock_an_in_flight_refresh() {
        let mut app = make_app();
        let _ = app.reload();
        let _ = app.update(Message::Finished(Ok(true)));
        assert!(app.busy);
        assert!(app.loading);
        let _ = app.update(Message::Resolution(1));
        assert_eq!(app.mode.as_ref().unwrap().width, 1920);
    }
}
