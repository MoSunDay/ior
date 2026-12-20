//! Pure-functional CLI argument parser for `ior-daemon`.

/// Runtime configuration flags for daemon execution mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonConfig {
    /// Terminate any previously running `ior-daemon` instance before starting.
    pub replace: bool,
    /// XIM server name advertised on X11/XWayland (`@im=<name>`).
    pub xim_name: String,
    /// Expose `org.freedesktop.portal.Fcitx` + `org.fcitx.Fcitx5` D-Bus frontend.
    pub enable_dbus_fcitx: bool,
    /// Expose `org.freedesktop.portal.IBus` D-Bus frontend.
    pub enable_dbus_ibus: bool,
    /// Start X11/XWayland XIM server when `DISPLAY` and `libxcb-imdkit` exist.
    pub enable_xim: bool,
    /// Register `org.kde.StatusNotifierItem` tray icon when a watcher exists.
    pub enable_tray: bool,
}

/// Top-level command selected on the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCommand {
    Run(DaemonConfig),
    Doctor,
    Status,
    Reload,
    Toggle,
    Version,
    Help,
}

/// Default daemon runtime configuration (all Linux frontends enabled).
pub fn default_config() -> DaemonConfig {
    DaemonConfig {
        replace: false,
        xim_name: "ior".to_string(),
        enable_dbus_fcitx: true,
        enable_dbus_ibus: true,
        enable_xim: true,
        enable_tray: true,
    }
}

/// Parses argv tokens (excluding argv[0]) into a [`CliCommand`].
pub fn parse_args<I, S>(args: I) -> Result<CliCommand, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut cfg = default_config();
    let mut mode: Option<CliCommand> = None;
    let mut iter = args.into_iter();

    while let Some(raw) = iter.next() {
        let arg = raw.as_ref();
        match arg {
            "-h" | "--help" => return Ok(CliCommand::Help),
            "-V" | "--version" => return Ok(CliCommand::Version),
            "--doctor" => set_mode(&mut mode, CliCommand::Doctor)?,
            "--status" => set_mode(&mut mode, CliCommand::Status)?,
            "--reload" => set_mode(&mut mode, CliCommand::Reload)?,
            "--toggle" => set_mode(&mut mode, CliCommand::Toggle)?,
            "--replace" | "-r" => cfg.replace = true,
            "--no-dbus-compat" => {
                cfg.enable_dbus_fcitx = false;
                cfg.enable_dbus_ibus = false;
            }
            "--no-dbus-fcitx" => cfg.enable_dbus_fcitx = false,
            "--no-dbus-ibus" => cfg.enable_dbus_ibus = false,
            "--no-xim" => cfg.enable_xim = false,
            "--no-tray" => cfg.enable_tray = false,
            "--xim-name" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "missing value after --xim-name".to_string())?;
                cfg.xim_name = validate_xim_name(val.as_ref())?;
            }
            _ if arg.starts_with("--xim-name=") => {
                let val = &arg["--xim-name=".len()..];
                cfg.xim_name = validate_xim_name(val)?;
            }
            _ => return Err(format!("unknown argument: {arg}")),
        }
    }

    Ok(mode.unwrap_or(CliCommand::Run(cfg)))
}

fn set_mode(slot: &mut Option<CliCommand>, next: CliCommand) -> Result<(), String> {
    if slot.is_some() {
        return Err("conflicting command flags specified".to_string());
    }
    *slot = Some(next);
    Ok(())
}

fn validate_xim_name(name: &str) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!("invalid --xim-name value: {name:?}"));
    }
    Ok(trimmed.to_string())
}

/// Returns human-readable CLI help text.
pub fn usage_text() -> &'static str {
    "\
ior-daemon — standalone pure-Rust Linux input method daemon (zero fcitx5/ibus)

USAGE:
  ior-daemon [OPTIONS]

DAEMON OPTIONS:
  -r, --replace           Replace an existing running ior-daemon instance
      --xim-name <NAME>   XIM server name (@im=<NAME>, default: ior)
      --no-dbus-compat    Disable both Fcitx and IBus D-Bus portal frontends
      --no-dbus-fcitx     Disable org.freedesktop.portal.Fcitx frontend
      --no-dbus-ibus      Disable org.freedesktop.portal.IBus frontend
      --no-xim            Disable X11/XWayland XIM server
      --no-tray           Disable StatusNotifierItem system tray icon

CONTROL COMMANDS:
      --doctor            Inspect Wayland/X11/D-Bus/XIM/voice environment
      --status            Query live daemon status over control socket
      --reload            Hot-reload config.toml and personal lexicon
      --toggle            Toggle Chinese/English input mode
  -V, --version           Print version information
  -h, --help              Print this help message
"
}

/// Returns version string aligned with workspace crate version.
pub fn version_text() -> String {
    format!("ior-daemon {}", env!("CARGO_PKG_VERSION"))
}
