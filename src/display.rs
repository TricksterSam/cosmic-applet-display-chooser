use cosmic_randr::context::HeadConfiguration;
use cosmic_randr::{AdaptiveSyncAvailability, AdaptiveSyncStateExt, Context, Message, Receiver};
use serde::{Deserialize, Serialize};
use wayland_client::{EventQueue, protocol::wl_output::Transform};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub refresh: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Display {
    pub name: String,
    pub description: String,
    pub enabled: bool,
    pub mirror: Option<String>,
    pub modes: Vec<Mode>,
    pub current: Option<Mode>,
    pub scale: f64,
    pub x: i32,
    pub y: i32,
    pub transform: u8,
    pub vrr: Option<u8>,
    pub vrr_supported: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Change {
    pub name: String,
    pub mode: Mode,
    pub scale: f64,
    pub x: i32,
    pub y: i32,
    pub transform: u8,
    pub vrr: Option<u8>,
    pub mirror: Option<String>,
}

struct Connection {
    context: Context,
    queue: EventQueue<Context>,
    rx: Receiver,
}

impl Connection {
    async fn new() -> Result<Self, String> {
        let (tx, rx) = cosmic_randr::channel();
        let (context, queue) = cosmic_randr::connect(tx).map_err(|e| e.to_string())?;
        let mut connection = Self { context, queue, rx };
        tokio::time::timeout(std::time::Duration::from_secs(8), connection.wait(false))
            .await
            .map_err(|_| "Timed out waiting for the COSMIC display manager".to_string())??;
        Ok(connection)
    }

    async fn wait(&mut self, configuration: bool) -> Result<(), String> {
        loop {
            while let Some(message) = self.rx.try_recv() {
                match message {
                    Message::ManagerDone if !configuration => return Ok(()),
                    Message::ConfigurationSucceeded if configuration => return Ok(()),
                    Message::ConfigurationFailed => {
                        return Err("Display configuration was rejected".into());
                    }
                    Message::ConfigurationCancelled => {
                        return Err("Display configuration was cancelled".into());
                    }
                    Message::ManagerFinished | Message::Unsupported => {
                        return Err("COSMIC display management is unavailable".into());
                    }
                    _ => {}
                }
            }
            self.context
                .dispatch(&mut self.queue)
                .await
                .map_err(|e| e.to_string())?;
        }
    }

    fn snapshot(&self) -> Result<Vec<Display>, String> {
        let mut displays = Vec::new();
        for head in self.context.output_heads.values() {
            let convert_mode = |mode: &cosmic_randr::OutputMode| -> Result<Mode, String> {
                if mode.width <= 0 || mode.height <= 0 || mode.refresh <= 0 {
                    return Err(format!("Invalid mode reported for {}", head.name));
                }
                Ok(Mode {
                    width: mode.width as u32,
                    height: mode.height as u32,
                    refresh: mode.refresh as u32,
                })
            };
            let mut modes: Vec<_> = head
                .modes
                .values()
                .map(convert_mode)
                .collect::<Result<_, _>>()?;
            modes.sort_by(|a, b| {
                (b.width, b.height, b.refresh).cmp(&(a.width, a.height, a.refresh))
            });
            modes.dedup();
            let current = head
                .current_mode
                .as_ref()
                .and_then(|id| head.modes.get(id))
                .map(convert_mode)
                .transpose()?;
            let orientation = match head.transform {
                Some(orientation) => orientation,
                None if !head.enabled => Transform::Normal,
                None => return Err(format!("Orientation is unavailable for {}", head.name)),
            };
            let transform = match orientation {
                Transform::Normal => 0,
                Transform::_90 => 1,
                Transform::_180 => 2,
                Transform::_270 => 3,
                Transform::Flipped => 4,
                Transform::Flipped90 => 5,
                Transform::Flipped180 => 6,
                Transform::Flipped270 => 7,
                _ => return Err(format!("Unknown orientation for {}", head.name)),
            };
            let vrr = match head.adaptive_sync {
                Some(AdaptiveSyncStateExt::Disabled) => Some(0),
                Some(AdaptiveSyncStateExt::Automatic) => Some(1),
                Some(AdaptiveSyncStateExt::Always) => Some(2),
                None => None,
                _ => {
                    return Err(format!(
                        "Unknown variable refresh rate state for {}",
                        head.name
                    ));
                }
            };
            displays.push(Display {
                name: head.name.clone(),
                description: if head.description.is_empty() {
                    head.name.clone()
                } else {
                    format!("{} ({})", head.description, head.name)
                },
                enabled: head.enabled,
                mirror: head.mirroring.clone(),
                modes,
                current,
                scale: head.scale,
                x: head.position_x,
                y: head.position_y,
                transform,
                vrr,
                vrr_supported: matches!(
                    head.adaptive_sync_support,
                    Some(
                        AdaptiveSyncAvailability::Supported
                            | AdaptiveSyncAvailability::RequiresModeset
                    )
                ),
            });
        }
        displays.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(displays)
    }
}

pub async fn list() -> Result<Vec<Display>, String> {
    Connection::new().await?.snapshot()
}

fn command_plan(current: &Display, change: &Change) -> Result<Vec<Vec<String>>, String> {
    let mut commands = Vec::new();
    if current.mirror != change.mirror {
        if let Some(source) = &change.mirror {
            commands.push(vec!["mirror".into(), change.name.clone(), source.clone()]);
        }
    }

    let mode_changed = current.current.as_ref() != Some(&change.mode);
    let scale_changed = current.scale != change.scale;
    let transform_changed = current.transform != change.transform;
    let vrr_changed = change.vrr.is_some() && current.vrr != change.vrr;
    let position_changed = change.mirror.is_none()
        && (current.x != change.x
            || current.y != change.y
            || current.mirror.is_some()
            || !current.enabled);
    if mode_changed || scale_changed || transform_changed || vrr_changed || position_changed {
        let transforms = [
            "normal",
            "rotate90",
            "rotate180",
            "rotate270",
            "flipped",
            "flipped90",
            "flipped180",
            "flipped270",
        ];
        let mut args = vec![
            "mode".into(),
            "--refresh".into(),
            format!(
                "{}.{:03}",
                change.mode.refresh / 1000,
                change.mode.refresh % 1000
            ),
        ];
        if scale_changed {
            args.extend(["--scale".into(), change.scale.to_string()]);
        }
        if transform_changed {
            let transform = transforms
                .get(usize::from(change.transform))
                .ok_or("Invalid orientation")?;
            args.extend(["--transform".into(), (*transform).into()]);
        }
        if vrr_changed {
            let value = match change.vrr {
                Some(0) => "false",
                Some(1) => "automatic",
                Some(2) => "true",
                _ => return Err("Invalid variable refresh rate".into()),
            };
            args.extend(["--adaptive-sync".into(), value.into()]);
        }
        if position_changed {
            args.extend([
                "--pos-x".into(),
                change.x.to_string(),
                "--pos-y".into(),
                change.y.to_string(),
            ]);
        }
        args.extend([
            change.name.clone(),
            change.mode.width.to_string(),
            change.mode.height.to_string(),
        ]);
        commands.push(args);
    }
    Ok(commands)
}

async fn run_commands(commands: &[Vec<String>]) -> Result<(), String> {
    for args in commands {
        let mut command = tokio::process::Command::new("cosmic-randr");
        command.args(args).kill_on_drop(true);
        let output = tokio::time::timeout(std::time::Duration::from_secs(12), command.output())
            .await
            .map_err(|_| "Timed out applying the display configuration".to_string())?
            .map_err(|e| format!("Could not run cosmic-randr: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "cosmic-randr failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
    }
    Ok(())
}

fn head_config(change: &Change) -> Result<HeadConfiguration, String> {
    if !change.scale.is_finite() || !(0.5..=4.0).contains(&change.scale) {
        return Err("Scale must be between 50% and 400%".into());
    }
    let transform = match change.transform {
        0 => Transform::Normal,
        1 => Transform::_90,
        2 => Transform::_180,
        3 => Transform::_270,
        4 => Transform::Flipped,
        5 => Transform::Flipped90,
        6 => Transform::Flipped180,
        7 => Transform::Flipped270,
        _ => return Err("Invalid orientation".into()),
    };
    let adaptive_sync = match change.vrr {
        None => None,
        Some(0) => Some(AdaptiveSyncStateExt::Disabled),
        Some(1) => Some(AdaptiveSyncStateExt::Automatic),
        Some(2) => Some(AdaptiveSyncStateExt::Always),
        _ => return Err("Invalid variable refresh rate".into()),
    };
    Ok(HeadConfiguration {
        size: Some((change.mode.width, change.mode.height)),
        refresh: Some(change.mode.refresh as f32 / 1000.0),
        scale: Some(change.scale),
        transform: Some(transform),
        adaptive_sync,
        pos: change.mirror.is_none().then_some((change.x, change.y)),
    })
}

async fn configure(
    connection: &mut Connection,
    changes: &[Change],
    disabled: &[String],
) -> Result<(), String> {
    let mut config = connection.context.create_output_config();
    for name in disabled {
        config.disable_head(name).map_err(|e| e.to_string())?;
    }
    for change in changes {
        let head = head_config(change)?;
        if let Some(mirror) = &change.mirror {
            config
                .mirror_head(&change.name, mirror, Some(head))
                .map_err(|e| e.to_string())?;
        } else {
            config
                .enable_head(&change.name, Some(head))
                .map_err(|e| e.to_string())?;
        }
    }
    config.apply();
    tokio::time::timeout(std::time::Duration::from_secs(8), connection.wait(true))
        .await
        .map_err(|_| "Timed out waiting for the display configuration".to_string())?
}

pub async fn try_change(change: Change) -> Result<Vec<Display>, String> {
    head_config(&change)?;
    let connection = Connection::new().await?;
    let original = connection.snapshot()?;
    for display in &original {
        if display.enabled && display.current.is_none() {
            return Err(format!(
                "Cannot safely revert {}: current mode is unknown",
                display.name
            ));
        }
    }
    let selected = original
        .iter()
        .find(|display| display.name == change.name)
        .ok_or("The display is no longer connected")?;
    if !selected.modes.contains(&change.mode) {
        return Err("The selected mode is no longer available".into());
    }
    if let Some(name) = &change.mirror {
        if name == &change.name
            || !original
                .iter()
                .any(|d| d.name == *name && d.enabled && d.mirror.is_none())
        {
            return Err("The mirror source is no longer available".into());
        }
    }
    let connection = Connection::new().await?;
    if connection.snapshot()? != original {
        return Err("Display configuration changed; refresh and try again".into());
    }
    let commands = command_plan(selected, &change)?;
    if let Err(error) = run_commands(&commands).await {
        return match restore(&original, &change.name).await {
            Ok(()) => Err(format!("{error}; previous settings restored")),
            Err(restore_error) => Err(format!(
                "{error}; could not restore previous settings: {restore_error}"
            )),
        };
    }
    Ok(original)
}

pub async fn restore(original: &[Display], changed_name: &str) -> Result<(), String> {
    let connection = Connection::new().await?;
    let current = connection.snapshot()?;
    let mut changes = Vec::new();
    let mut disabled = Vec::new();
    for display in original {
        if !current.iter().any(|d| d.name == display.name) {
            return Err(format!("Cannot restore: {} is disconnected", display.name));
        }
        if !display.enabled {
            disabled.push(display.name.clone());
            continue;
        }
        let mode = display
            .current
            .clone()
            .ok_or_else(|| format!("Cannot restore {}: current mode is unknown", display.name))?;
        changes.push(Change {
            name: display.name.clone(),
            mode,
            scale: display.scale,
            x: display.x,
            y: display.y,
            transform: display.transform,
            vrr: if display.vrr_supported {
                display.vrr
            } else {
                None
            },
            mirror: display.mirror.clone(),
        });
    }
    // Let COSMIC RandR restore the changed mode and realign its logical output,
    // then restore the complete original layout atomically.
    let cli_result = match (
        current.iter().find(|display| display.name == changed_name),
        changes.iter().find(|change| change.name == changed_name),
    ) {
        (Some(current), Some(change)) => match command_plan(current, change) {
            Ok(commands) => run_commands(&commands).await,
            Err(error) => Err(error),
        },
        _ => Ok(()),
    };
    let mut connection = Connection::new().await?;
    let restore_result = configure(&mut connection, &changes, &disabled).await;
    match (cli_result, restore_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(error), Ok(())) => Err(format!(
            "Restored display configuration, but output realignment failed: {error}"
        )),
        (Ok(()), Err(error)) => Err(error),
        (Err(cli), Err(restore)) => Err(format!(
            "Output realignment failed: {cli}; restore failed: {restore}"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change() -> Change {
        Change {
            name: "DP-1".into(),
            mode: Mode {
                width: 1920,
                height: 1080,
                refresh: 59940,
            },
            scale: 1.5,
            x: -100,
            y: 200,
            transform: 1,
            vrr: Some(1),
            mirror: None,
        }
    }

    fn display() -> Display {
        let c = change();
        Display {
            name: c.name,
            description: "Test display".into(),
            enabled: true,
            mirror: None,
            modes: vec![c.mode.clone()],
            current: Some(c.mode),
            scale: c.scale,
            x: c.x,
            y: c.y,
            transform: c.transform,
            vrr: c.vrr,
            vrr_supported: true,
        }
    }

    #[test]
    fn resolution_changes_use_settings_mode_command_without_unrelated_options() {
        let original = display();
        let mut next = change();
        next.mode = Mode {
            width: 1280,
            height: 720,
            refresh: 60002,
        };
        assert_eq!(
            command_plan(&original, &next).unwrap(),
            vec![vec!["mode", "--refresh", "60.002", "DP-1", "1280", "720"]]
        );
    }

    #[test]
    fn mirrored_and_extended_changes_use_cosmic_randr_operations() {
        let original = display();
        let mut next = change();
        next.mirror = Some("eDP-1".into());
        assert_eq!(
            command_plan(&original, &next).unwrap(),
            vec![vec!["mirror", "DP-1", "eDP-1"]]
        );
        let mut mirrored = original;
        mirrored.mirror = next.mirror;
        let extended = change();
        assert_eq!(
            command_plan(&mirrored, &extended).unwrap(),
            vec![vec![
                "mode",
                "--refresh",
                "59.940",
                "--pos-x",
                "-100",
                "--pos-y",
                "200",
                "DP-1",
                "1920",
                "1080"
            ]]
        );
    }

    #[test]
    fn preserves_mode_position_and_millihertz() {
        let head = head_config(&change()).unwrap();
        assert_eq!(head.size, Some((1920, 1080)));
        assert_eq!(head.refresh, Some(59.94));
        assert_eq!(head.pos, Some((-100, 200)));
    }

    #[test]
    fn mirrored_heads_do_not_include_position() {
        let mut c = change();
        c.mirror = Some("eDP-1".into());
        assert!(head_config(&c).unwrap().pos.is_none());
    }

    #[test]
    fn rejects_invalid_scale_and_enum_values() {
        let mut c = change();
        c.scale = f64::NAN;
        assert!(head_config(&c).is_err());
        c.scale = 1.0;
        c.transform = 8;
        assert!(head_config(&c).is_err());
        c.transform = 0;
        c.vrr = Some(3);
        assert!(head_config(&c).is_err());
    }

    #[test]
    #[ignore = "requires a running COSMIC Wayland session"]
    fn discovers_live_displays() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let displays = runtime
            .block_on(list())
            .expect("query COSMIC display manager");
        assert!(displays.iter().any(|d| d.enabled && d.current.is_some()));
    }
}
