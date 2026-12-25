use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use clap::Parser;
use fernsicht_host_agent::{
    AudioKind, CaptureKind, EncoderKind, HostAgent, HostConfig, HostDescription, HostSecurity,
    InputKind, MicrophoneKind, PAIRING_OPEN_FOR,
};

/// Fernsicht host: streams this computer's screen to paired clients.
/// Without a command it runs the host; the commands talk to a running host
/// (e.g. the system service).
#[derive(Parser, Debug)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,
    /// The running host's control socket (default: /run/fernsicht/control.sock
    /// for the service, else in the user's runtime directory).
    #[arg(long, global = true)]
    control: Option<std::path::PathBuf>,
    /// UDP address to listen on.
    #[arg(long, default_value = "0.0.0.0:47800")]
    bind: String,
    /// Upper bound for the stream resolution. A client asking for the
    /// host's resolution gets the screen's, scaled down to fit this.
    #[arg(long, default_value_t = 3840)]
    max_width: u16,
    #[arg(long, default_value_t = 2160)]
    max_height: u16,
    /// Upper bound for the frame rate a client may request.
    #[arg(long, default_value_t = 144)]
    max_fps: u16,
    /// Upper bound for the bitrate a client may request, kbit/s.
    #[arg(long, default_value_t = 80_000)]
    max_bitrate: u32,
    /// Drop this fraction of outgoing video packets (e.g. 0.01 = 1 %).
    #[arg(long, default_value_t = 0.0)]
    loss: f64,
    /// Highest pacing rate in Mbit/s for what goes beyond a 64 KiB burst
    /// (keyframes); below it, the rate the client measures the path deliver.
    #[arg(long, default_value_t = 400)]
    pace_mbit: u64,
    /// Video encoder: "auto" (the GPU's: VAAPI on AMD/Intel, NVENC on
    /// NVIDIA), "vaapi", "nvenc", "vulkan" (Vulkan Video on any GPU) or
    /// "synthetic" (no GPU, no real picture); the hardware ones need the
    /// build features "vaapi"/"nvidia"/"vulkan".
    #[arg(long, value_enum, default_value_t = EncoderArg::Synthetic)]
    encoder: EncoderArg,
    /// GPU render node for --encoder vaapi and vulkan.
    #[arg(long, default_value = "/dev/dri/renderD128")]
    render_node: String,
    /// Picture source: "test-pattern" or "kms" (the monitor; needs a build
    /// with the "kms" feature and CAP_SYS_ADMIN, see docs/kms-capture.md).
    #[arg(long, value_enum, default_value_t = CaptureArg::TestPattern)]
    capture: CaptureArg,
    /// Sound to send: "desktop" (what this computer plays), "tone" (a
    /// 440 Hz test tone) or "off". Default: desktop with --capture kms,
    /// off with the test pattern.
    #[arg(long, value_enum)]
    audio: Option<AudioArg>,
    /// Open pairing for 5 minutes: shows a PIN to enter on the new device
    /// (fernsicht-client pair HOST PIN).
    #[arg(long)]
    pair: bool,
    /// Where the host's key and paired clients are kept (default:
    /// /var/lib/fernsicht as root, else ~/.config/fernsicht/host).
    #[arg(long)]
    state_dir: Option<std::path::PathBuf>,
    /// Accept mouse and keyboard from paired clients (virtual devices
    /// through /dev/uinput).
    #[arg(long)]
    input: bool,
    /// Take no sound from the microphones of clients that control the
    /// desktop (it appears here as a microphone of its own).
    #[arg(long)]
    no_microphone: bool,
    /// Do not share the desktop's clipboard with clients that control it.
    #[arg(long)]
    no_clipboard: bool,
    /// Take no files from clients that control the desktop (they go to the
    /// desktop user's download folder).
    #[arg(long)]
    no_files: bool,
    /// TCP address of the web viewer (page and API for browsers).
    #[arg(long, default_value = "0.0.0.0:47800")]
    web: String,
    /// No web viewer.
    #[arg(long)]
    no_web: bool,
    /// Leave the GPU's clocks alone during sessions (by default they are
    /// raised while someone watches, see docs/installation.md; also switchable
    /// in the app).
    #[arg(long)]
    no_gpu_boost: bool,
    /// The built web viewer (web/viewer/dist). Default:
    /// ../share/fernsicht/viewer next to this program, if it exists.
    #[arg(long)]
    web_root: Option<std::path::PathBuf>,
    /// The web viewer's certificate for HTTPS (PEM, with its chain).
    /// Default: Tailscale's for the host's name there, where it has one, else
    /// one the host signs itself.
    #[arg(long, requires = "web_key")]
    web_cert: Option<std::path::PathBuf>,
    /// The key of `--web-cert` (PEM).
    #[arg(long, requires = "web_cert")]
    web_key: Option<std::path::PathBuf>,
    /// Does not ask the Tailscale on this machine for the host's name,
    /// address and certificate there.
    #[arg(long)]
    no_tailscale: bool,
    /// NVENC: CUDA device index of the NVIDIA GPU.
    #[arg(long, default_value_t = 0)]
    cuda_device: u32,
    /// KMS: card node, e.g. /dev/dri/card1 (default: first with a display).
    #[arg(long)]
    kms_card: Option<String>,
    /// KMS: connector, e.g. DP-1 (default: first active display).
    #[arg(long)]
    kms_connector: Option<String>,
}

#[derive(clap::Subcommand, Debug)]
enum Command {
    /// Open pairing on the running host and show the PIN to enter on the
    /// new device (fernsicht-client pair HOST PIN).
    Pair,
    /// Show the running host: its key, paired devices, the session.
    Status,
    /// Forget a paired device (its name or key); its session ends.
    Unpair { device: String },
    /// What a paired device (its name or key) may do: control this
    /// computer, or only watch. Ends its session.
    Access { device: String, may: AccessArg },
    /// Send files to the connected device's download folder.
    Send {
        #[arg(required = true)]
        files: Vec<std::path::PathBuf>,
    },
    /// End the running session (a device's or a browser's).
    Disconnect,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
enum AccessArg {
    /// See and hear it, and use mouse, keyboard, gamepads and clipboard.
    Control,
    /// See and hear it.
    Watch,
}

/// Commands for a running host.
fn command(cmd: Command, control: Option<std::path::PathBuf>) -> anyhow::Result<()> {
    use fernsicht_host_agent::control::{
        PairingOpened, Request, Status, ask, request, request_with,
    };
    let path = control.unwrap_or_else(fernsicht_host_agent::control::running_host_path);
    match cmd {
        Command::Pair => {
            let r: PairingOpened = ask(&path, &Request::Pair)?;
            println!(
                "Pairing open for {} minutes. PIN: {}",
                r.expires_in_s / 60,
                r.pin
            );
            println!("On the new device: fernsicht-client pair <this address> <PIN>");
        }
        Command::Status => {
            let r: Status = ask(&path, &Request::Status)?;
            println!("Host {} (key {})", r.name, r.key);
            match r.session {
                Some(s) => println!(
                    "Connected: {} ({}), {}×{} at {} fps{}",
                    s.client,
                    s.address,
                    s.width,
                    s.height,
                    s.fps,
                    if s.encrypted { ", encrypted" } else { "" }
                ),
                None => println!("No connection."),
            }
            if let Some(secs) = r.pairing {
                println!("Pairing open, {secs} s left.");
            }
            println!("Paired devices: {}", r.paired.len());
            for p in r.paired {
                let watches = if p.view_only {
                    "  (may only watch)"
                } else {
                    ""
                };
                println!("  {}  {}{watches}", p.name, p.key);
            }
        }
        Command::Unpair { device } => {
            request(
                &path,
                &Request::Unpair {
                    device: Some(device.clone()),
                },
            )?;
            println!("{device} removed.");
        }
        Command::Access { device, may } => {
            let view_only = may == AccessArg::Watch;
            request(
                &path,
                &Request::Access {
                    device: device.clone(),
                    view_only,
                },
            )?;
            let may = if view_only {
                "only watch"
            } else {
                "control this computer"
            };
            println!("{device} may {may}.");
        }
        Command::Send { files } => {
            use anyhow::Context;
            for file in files {
                let file_path =
                    std::path::absolute(&file).with_context(|| format!("{}", file.display()))?;
                anyhow::ensure!(file_path.is_file(), "{} is not a file", file.display());
                let open = std::fs::File::open(&file_path)
                    .with_context(|| format!("{}", file.display()))?;
                request_with(&path, &Request::Send { path: file_path }, Some(&open))?;
                println!("{} is on its way.", file.display());
            }
        }
        Command::Disconnect => {
            request(&path, &Request::Disconnect)?;
            println!("Session ended.");
        }
    }
    Ok(())
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum AudioArg {
    Desktop,
    Tone,
    Off,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum CaptureArg {
    TestPattern,
    Kms,
}

#[derive(clap::ValueEnum, Clone, Copy, Debug)]
enum EncoderArg {
    Auto,
    Synthetic,
    Vaapi,
    Nvenc,
    Vulkan,
}

fn hostname() -> String {
    fernsicht_core::sysinfo::hostname().unwrap_or_else(|| "host".into())
}

/// Root (a service, or sudo for KMS capture) keeps its key in /var/lib;
/// a user in ~/.config.
fn default_state_dir() -> std::path::PathBuf {
    if std::fs::metadata("/proc/self").is_ok_and(|m| {
        use std::os::unix::fs::MetadataExt;
        m.uid() == 0
    }) {
        return "/var/lib/fernsicht".into();
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| ".".into());
    base.join("fernsicht").join("host")
}

/// The viewer installed next to this program (packaging/install-host.sh).
fn installed_viewer() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.parent()?.join("share/fernsicht/viewer");
    dir.join("index.html").is_file().then_some(dir)
}

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args = Args::parse();
    if let Some(cmd) = args.command {
        return command(cmd, args.control);
    }
    let capture = match args.capture {
        CaptureArg::TestPattern => CaptureKind::TestPattern,
        CaptureArg::Kms => CaptureKind::Kms {
            card: args.kms_card,
            connector: args.kms_connector,
        },
    };
    let encoder = match args.encoder {
        EncoderArg::Auto => fernsicht_host_agent::auto_encoder(&capture)?,
        EncoderArg::Synthetic => EncoderKind::Synthetic,
        EncoderArg::Vaapi => EncoderKind::Vaapi {
            render_node: args.render_node,
        },
        EncoderArg::Nvenc => EncoderKind::Nvenc {
            gpu: args.cuda_device,
        },
        EncoderArg::Vulkan => EncoderKind::Vulkan {
            render_node: args.render_node,
        },
    };
    let cfg = HostConfig {
        control: Some(
            args.control
                .unwrap_or_else(fernsicht_host_agent::control::default_path),
        ),
        bind: args.bind,
        max_width: args.max_width,
        max_height: args.max_height,
        max_fps: args.max_fps,
        max_bitrate_kbps: args.max_bitrate,
        loss: args.loss,
        pace_bytes_per_sec: args.pace_mbit * 1_000_000 / 8,
        capture,
        audio: match (args.audio, args.capture) {
            (Some(AudioArg::Desktop), _) | (None, CaptureArg::Kms) => AudioKind::Desktop,
            (Some(AudioArg::Tone), _) => AudioKind::Tone,
            (Some(AudioArg::Off), _) | (None, CaptureArg::TestPattern) => AudioKind::Off,
        },
        input: if args.input {
            InputKind::Uinput
        } else {
            InputKind::Off
        },
        microphone: if args.no_microphone {
            MicrophoneKind::Off
        } else {
            MicrophoneKind::Desktop
        },
        clipboard: if args.no_clipboard {
            fernsicht_clipboard::Place::Off
        } else {
            fernsicht_clipboard::Place::Here
        },
        files: if args.no_files {
            fernsicht_files::place::Folder::Off
        } else {
            fernsicht_files::place::Folder::Downloads
        },
        description: HostDescription::of_this_machine(&encoder),
        web: (!args.no_web).then(|| args.web.clone()),
        web_root: args.web_root.clone().or_else(installed_viewer),
        encoder,
        encoder_follows_capture: matches!(args.encoder, EncoderArg::Auto),
        tailscale: (!args.no_tailscale)
            .then(|| fernsicht_host_agent::tailscale::DEFAULT_SOCKET.into()),
        // The test pattern needs no screen.
        keep_awake: matches!(args.capture, CaptureArg::Kms),
        ..HostConfig::default()
    };
    let dir = args.state_dir.clone().unwrap_or_else(default_state_dir);
    let security = HostSecurity::load(&dir, &hostname())?;
    log::info!(
        "host key {} ({}), {} paired client(s)",
        security.public_key().fingerprint(),
        dir.display(),
        security.paired().len()
    );
    if args.pair {
        let pin = fernsicht_secure::pairing::new_pin();
        security.open_pairing(&pin);
        println!(
            "Pairing open for {} minutes. PIN: {pin}",
            PAIRING_OPEN_FOR.as_secs() / 60
        );
    }
    let mut settings = fernsicht_host_agent::HostSettings::load(dir.join("settings.json"));
    if args.no_gpu_boost {
        settings = settings.without_gpu_boost();
    }
    // SAFETY: geteuid has no preconditions.
    let root = unsafe { libc::geteuid() } == 0;
    let cfg = HostConfig {
        security: Some(std::sync::Arc::new(security)),
        settings: Arc::new(settings),
        web_certificate: match (&args.web_cert, &args.web_key) {
            (Some(cert), Some(key)) => fernsicht_host_agent::Certificate::Files {
                cert: cert.clone(),
                key: key.clone(),
            },
            _ => fernsicht_host_agent::Certificate::Kept(dir.clone()),
        },
        // In the state directory: systemd empties /run/fernsicht on stop.
        power_record: root.then(|| dir.join("gpu-power.json")),
        ..cfg
    };
    let stop = Arc::new(AtomicBool::new(false));
    // Before any thread starts: SIGTERM (systemctl stop) and Ctrl+C end the
    // session cleanly, with Bye and the GPU's clocks put back.
    fernsicht_core::signal::stop_on_signals(stop.clone())?;
    let agent = HostAgent::bind(cfg)?;
    log::info!("listening on {}", agent.local_addr()?);
    if let Some(web) = agent.web_addr() {
        log::info!("web viewer on http://{web} and https://{web}");
    }
    let ended = agent.run(stop);
    if let Err(e) = &ended
        && e.is::<fernsicht_host_agent::EncoderHung>()
    {
        log::error!("{e}");
        // SAFETY: ends the process at once. The hung thread still holds
        // the driver; exit handlers (CUDA's among them) could wait on it.
        unsafe { libc::_exit(1) };
    }
    ended
}
