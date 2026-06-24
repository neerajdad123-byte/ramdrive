use clap::{Parser, Subcommand};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use std::thread;

// ── CLI ───────────────────────────────────────────────────────────

#[derive(Parser)]
#[command(name = "ramdrive", about = "Compressed RAM disk for Chrome", version)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Install ImDisk driver and set up RAM disk
    Setup,
    /// Create RAM disk + copy Chrome profile + launch Chrome
    Start {
        /// RAM disk size (e.g. 2G, 4096M, 1G). Default: 2G
        #[arg(short, long, default_value = "2G")]
        size: String,
    },
    /// Save RAM disk contents to disk and destroy it
    Stop,
    /// Show RAM disk and Chrome profile status
    Status,
    /// Launch Chrome using the RAM disk profile (disk must exist)
    Launch,
    /// Save RAM disk snapshot to persistent storage
    Save,
    /// Restore RAM disk from persistent storage
    Restore,
}

// ── Constants ─────────────────────────────────────────────────────

const RAMDRIVE_LETTER: &str = "R:";
const RAMDRIVE_LABEL: &str = "RAMDrive";
const PERSIST_DIR: &str = "ramdrive_persist";
const CHROME_USER_DATA: &str = "User Data";
const CHROME_EXE_PATHS: &[&str] = &[
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
];

// ── Helpers ───────────────────────────────────────────────────────

fn run_cmd(program: &str, args: &[&str]) -> io::Result<std::process::Output> {
    Command::new(program)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
}

fn run_cmd_verbose(program: &str, args: &[&str]) -> io::Result<()> {
    println!("  Running: {} {}", program, args.join(" "));
    let output = run_cmd(program, args)?;
    if !output.stdout.is_empty() {
        print!("{}", String::from_utf8_lossy(&output.stdout));
    }
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        eprintln!("  ERROR: {}", stderr.trim());
        return Err(io::Error::new(io::ErrorKind::Other, stderr.trim().to_string()));
    }
    Ok(())
}

fn admin_check() -> bool {
    // Quick check: try creating a dir in a protected location
    run_cmd("net", &["session"]).map(|o| o.status.success()).unwrap_or(false)
}

fn find_chrome_exe() -> Option<PathBuf> {
    for p in CHROME_EXE_PATHS {
        let path = Path::new(p);
        if path.exists() {
            return Some(path.to_path_buf());
        }
    }
    // Try registry-based discovery via `where chrome`
    if let Ok(output) = run_cmd("where", &["chrome"]) {
        let stdout = String::from_utf8_lossy(&output.stdout);
        for line in stdout.lines() {
            let p = Path::new(line.trim());
            if p.exists() {
                return Some(p.to_path_buf());
            }
        }
    }
    None
}

fn local_appdata() -> PathBuf {
    PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into()))
}

fn chrome_profile_dir() -> PathBuf {
    local_appdata()
        .join("Google")
        .join("Chrome")
        .join(CHROME_USER_DATA)
}

fn persist_dir() -> PathBuf {
    local_appdata().join(PERSIST_DIR)
}

// ── ImDisk Management ─────────────────────────────────────────────

fn imdisk_installed() -> bool {
    run_cmd("imdisk", &["--version"])
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn install_imdisk() -> io::Result<()> {
    if imdisk_installed() {
        println!("✓ ImDisk already installed");
        return Ok(());
    }

    println!("Installing ImDisk Toolkit...");

    // Try winget first
    let winget_check = run_cmd("winget", &["--version"]);
    if winget_check.map(|o| o.status.success()).unwrap_or(false) {
        println!("  Using winget...");
        let status = Command::new("winget")
            .args(["install", "-e", "--id", "LTRData.ImDiskToolkit", "--accept-source-agreements", "--accept-package-agreements"])
            .stdin(Stdio::null())
            .status()?;
        if status.success() {
            println!("✓ ImDisk installed via winget");
            // ImDisk needs a reboot or driver start sometimes; try starting the service
            let _ = run_cmd("sc", &["start", "ImDskSvc"]);
            thread::sleep(Duration::from_secs(2));
            if imdisk_installed() {
                return Ok(());
            }
        }
    }

    // Fallback: direct download
    println!("  winget failed or not available. Downloading from SourceForge...");
    let url = "https://sourceforge.net/projects/imdisk-toolkit/files/latest/download";
    let installer_path = std::env::temp_dir().join("ImDiskInstall.exe");

    // Use PowerShell to download
    let ps_script = format!(
        r#"Invoke-WebRequest -Uri "{}" -OutFile "{}" -UseBasicParsing"#,
        url,
        installer_path.display()
    );
    let status = Command::new("powershell")
        .args(["-NoProfile", "-Command", &ps_script])
        .status()?;
    if !status.success() {
        return Err(io::Error::new(io::ErrorKind::Other, "Failed to download ImDisk"));
    }

    println!("  Running installer (silent)...");
    let status = Command::new(&installer_path)
        .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
        .status()?;
    if !status.success() {
        return Err(io::Error::new(io::ErrorKind::Other, "ImDisk installation failed"));
    }

    // Start the service
    let _ = run_cmd("sc", &["start", "ImDskSvc"]);
    thread::sleep(Duration::from_secs(3));

    if imdisk_installed() {
        println!("✓ ImDisk installed successfully");
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::Other,
            "ImDisk installed but not found on PATH. Try restarting your terminal or rebooting."
        ))
    }
}

// ── RAM Disk Operations ───────────────────────────────────────────

fn ramdisk_exists() -> bool {
    Path::new(&format!("{}\\", RAMDRIVE_LETTER)).exists()
}

fn ramdisk_create(size: &str) -> io::Result<()> {
    if ramdisk_exists() {
        println!("RAM disk {} already exists. Destroying old one first...", RAMDRIVE_LETTER);
        ramdisk_destroy()?;
    }

    println!("Creating {} RAM disk ({})...", RAMDRIVE_LETTER, size);
    // imdisk -a -s <size> -m R: -p "/fs:ntfs /q /c /v:RAMDrive"
    // /c enables NTFS compression on the volume
    let format_args = format!("/fs:ntfs /q /c /v:{}", RAMDRIVE_LABEL);
    run_cmd_verbose("imdisk", &[
        "-a",
        "-s", size,
        "-m", RAMDRIVE_LETTER,
        "-p", &format_args,
    ])?;

    // Verify
    if ramdisk_exists() {
        println!("✓ RAM disk {} created with NTFS compression", RAMDRIVE_LETTER);
        Ok(())
    } else {
        Err(io::Error::new(io::ErrorKind::Other, "RAM disk creation failed — drive not accessible"))
    }
}

fn ramdisk_destroy() -> io::Result<()> {
    if !ramdisk_exists() {
        println!("No RAM disk at {} to destroy", RAMDRIVE_LETTER);
        return Ok(());
    }
    println!("Removing RAM disk {}...", RAMDRIVE_LETTER);
    run_cmd_verbose("imdisk", &["-d", "-m", RAMDRIVE_LETTER])
}

fn ramdisk_used_bytes() -> Option<u64> {
    // Quick estimate: walk the drive
    let drive_root = format!("{}\\", RAMDRIVE_LETTER);
    let drive_path = Path::new(&drive_root);
    if !drive_path.exists() {
        return None;
    }
    let mut total: u64 = 0;
    fn walk(dir: &Path, total: &mut u64) {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    walk(&p, total);
                } else if let Ok(meta) = entry.metadata() {
                    *total += meta.len();
                }
            }
        }
    }
    walk(drive_path, &mut total);
    Some(total)
}

fn chrome_is_running() -> bool {
    run_cmd("tasklist", &["/fi", "IMAGENAME eq chrome.exe", "/nh"])
        .map(|o| {
            let stdout = String::from_utf8_lossy(&o.stdout);
            stdout.contains("chrome.exe")
        })
        .unwrap_or(false)
}

fn profile_on_ramdisk() -> PathBuf {
    Path::new(&format!("{}\\", RAMDRIVE_LETTER)).join(CHROME_USER_DATA)
}

fn copy_profile_to_ramdisk() -> io::Result<()> {
    let src = chrome_profile_dir();
    let dst = profile_on_ramdisk();

    if !src.exists() {
        println!("  No existing Chrome profile found at {}", src.display());
        return Ok(());
    }

    println!("  Copying Chrome profile to RAM disk...");
    println!("    From: {}", src.display());
    println!("    To:   {}", dst.display());

    // Use robocopy for speed and reliability (mirrors with retry)
    let status = Command::new("robocopy")
        .args([
            src.to_str().unwrap_or(""),
            dst.to_str().unwrap_or(""),
            "/MIR",    // mirror
            "/R:2",    // retry 2 times
            "/W:1",    // wait 1 sec between retries
            "/NP",     // no progress percentage (less noise)
            "/NDL",    // no directory list
            "/NFL",    // no file list
            "/NJH",    // no job header
            "/NJS",    // no job summary
        ])
        .status()?;

    // robocopy exit codes: 0-7 are success
    if status.code().unwrap_or(8) >= 8 {
        return Err(io::Error::new(io::ErrorKind::Other,
            format!("robocopy failed with exit code {:?}", status.code())
        ));
    }

    println!("  ✓ Profile copied to RAM disk");
    Ok(())
}

fn swap_profile_to_ramdisk() -> io::Result<()> {
    let original = chrome_profile_dir();
    let ramdisk = profile_on_ramdisk();
    let backup = original.with_file_name("User Data.ramdrive-backup");

    if !ramdisk.exists() {
        return Err(io::Error::new(io::ErrorKind::NotFound,
            "RAM disk profile not found. Run 'ramdrive start' first."
        ));
    }

    if chrome_is_running() {
        return Err(io::Error::new(io::ErrorKind::Other,
            "Chrome is running. Close all Chrome windows first."
        ));
    }

    println!("Switching Chrome to RAM disk profile...");

    // Strategy: rename original -> backup, then create junction: original -> ramdisk
    if original.exists() {
        // If backup already exists from a previous run, remove it
        if backup.exists() {
            println!("  Removing old backup...");
            fs::remove_dir_all(&backup)?;
        }
        println!("  Moving original profile to backup...");
        fs::rename(&original, &backup)?;
    }

    println!("  Creating junction: {} -> {}", original.display(), ramdisk.display());
    let junction_cmd = format!("mklink /J \"{}\" \"{}\"",
        original.display(),
        ramdisk.display()
    );
    run_cmd_verbose("cmd", &["/c", &junction_cmd])?;

    println!("✓ Chrome will now use the RAM disk profile");
    Ok(())
}

fn restore_profile_from_backup() -> io::Result<()> {
    let original = chrome_profile_dir();
    let backup = original.with_file_name("User Data.ramdrive-backup");

    if chrome_is_running() {
        return Err(io::Error::new(io::ErrorKind::Other,
            "Chrome is running. Close all Chrome windows first."
        ));
    }

    // Remove junction
    if original.exists() {
        let meta = fs::symlink_metadata(&original)?;
        if meta.file_type().is_symlink() || meta.file_type().is_dir() {
            // Check if it's a junction (reparse point)
            // On Windows, junctions are directories with reparse points
            // rmdir works on junctions
            let _ = Command::new("rmdir").arg(&original).status();
            // Fallback: just remove it
            if original.exists() {
                fs::remove_dir_all(&original)?;
            }
        }
    }

    if backup.exists() {
        println!("Restoring original Chrome profile from backup...");
        fs::rename(&backup, &original)?;
        println!("✓ Original profile restored");
    }

    Ok(())
}

// ── Persistence (save/restore RAM disk to disk) ──────────────────

fn save_ramdisk() -> io::Result<()> {
    if !ramdisk_exists() {
        return Err(io::Error::new(io::ErrorKind::NotFound,
            "No RAM disk to save. Run 'ramdrive start' first."
        ));
    }

    let dest = persist_dir();
    let ramdrive_root = format!("{}\\", RAMDRIVE_LETTER);
    let src = Path::new(&ramdrive_root);

    println!("Saving RAM disk snapshot to {}...", dest.display());

    // Remove old persist data
    if dest.exists() {
        fs::remove_dir_all(&dest)?;
    }
    fs::create_dir_all(&dest)?;

    // Use robocopy to mirror RAM disk to persistent storage
    let status = Command::new("robocopy")
        .args([
            src.to_str().unwrap_or(""),
            dest.to_str().unwrap_or(""),
            "/MIR",
            "/R:2", "/W:1",
            "/NP", "/NDL", "/NFL",
            "/NJH", "/NJS",
        ])
        .status()?;

    if status.code().unwrap_or(8) >= 8 {
        return Err(io::Error::new(io::ErrorKind::Other,
            format!("Save failed with exit code {:?}", status.code())
        ));
    }

    println!("✓ RAM disk saved to {}", dest.display());
    Ok(())
}

fn restore_ramdisk(size: &str) -> io::Result<()> {
    let src = persist_dir();
    if !src.exists() {
        return Err(io::Error::new(io::ErrorKind::NotFound,
            "No saved snapshot found. Run 'ramdrive save' first or use 'ramdrive start' for a fresh disk."
        ));
    }

    ramdisk_create(size)?;

    let ramdrive_root = format!("{}\\", RAMDRIVE_LETTER);
    let dest = Path::new(&ramdrive_root);
    println!("Restoring data from {}...", src.display());

    let status = Command::new("robocopy")
        .args([
            src.to_str().unwrap_or(""),
            dest.to_str().unwrap_or(""),
            "/MIR",
            "/R:2", "/W:1",
            "/NP", "/NDL", "/NFL",
            "/NJH", "/NJS",
        ])
        .status()?;

    if status.code().unwrap_or(8) >= 8 {
        return Err(io::Error::new(io::ErrorKind::Other,
            format!("Restore failed with exit code {:?}", status.code())
        ));
    }

    println!("✓ RAM disk restored from {}", src.display());
    Ok(())
}

fn launch_chrome() -> io::Result<()> {
    let chrome = find_chrome_exe()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Chrome not found"))?;

    if !ramdisk_exists() {
        return Err(io::Error::new(io::ErrorKind::NotFound,
            "RAM disk not active. Run 'ramdrive start' first."
        ));
    }

    if chrome_is_running() {
        println!("Chrome is already running.");
        return Ok(());
    }

    println!("Launching Chrome with RAM disk profile...");
    let _child = Command::new(&chrome)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    println!("✓ Chrome launched (profile on {})", RAMDRIVE_LETTER);
    Ok(())
}

// ── Status ────────────────────────────────────────────────────────

fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB"];
    let mut size = bytes as f64;
    let mut unit_idx = 0;
    while size >= 1024.0 && unit_idx < UNITS.len() - 1 {
        size /= 1024.0;
        unit_idx += 1;
    }
    format!("{:.1} {}", size, UNITS[unit_idx])
}

fn show_status() -> io::Result<()> {
    println!("╔════════════════════════════════════════╗");
    println!("║        RAMDrive Status                 ║");
    println!("╚════════════════════════════════════════╝");
    println!();

    // ImDisk
    if imdisk_installed() {
        println!("✓ ImDisk: installed");
    } else {
        println!("✗ ImDisk: NOT installed (run 'ramdrive setup')");
    }

    // RAM disk
    if ramdisk_exists() {
        let used = ramdisk_used_bytes();
        println!("✓ RAM disk: {} mounted", RAMDRIVE_LETTER);
        if let Some(u) = used {
            println!("  Used: {}", format_bytes(u));
        }
    } else {
        println!("✗ RAM disk: not mounted");
    }

    // Chrome
    match find_chrome_exe() {
        Some(p) => println!("✓ Chrome: {}", p.display()),
        None => println!("✗ Chrome: not found"),
    }

    if chrome_is_running() {
        println!("  Chrome is running");
    }

    // Profile
    let profile = chrome_profile_dir();
    if profile.exists() {
        let meta = fs::symlink_metadata(&profile).ok();
        let is_junction = meta.as_ref()
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        if is_junction {
            println!("✓ Chrome profile: junction → RAM disk");
        } else {
            println!("  Chrome profile: on disk ({} exists)", profile.display());
            let backup = profile.with_file_name("User Data.ramdrive-backup");
            if backup.exists() {
                println!("  Backup exists at: {}", backup.display());
            }
        }
    } else {
        println!("  Chrome profile: not found");
    }

    // Persistence
    let persist = persist_dir();
    if persist.exists() {
        let mut size: u64 = 0;
        if let Ok(entries) = fs::read_dir(&persist) {
            for entry in entries.flatten() {
                if let Ok(meta) = entry.metadata() {
                    size += meta.len();
                }
            }
        }
        println!("  Saved snapshot: {} ({})", persist.display(), format_bytes(size));
    }

    println!();
    Ok(())
}

// ── Main ──────────────────────────────────────────────────────────

fn main() -> io::Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::Setup => {
            println!("=== RAMDrive Setup ===");
            println!();

            if !admin_check() {
                eprintln!("⚠  Administrative privileges recommended.");
                eprintln!("   Run this terminal as Administrator for best results.");
                println!();
            }

            install_imdisk()?;

            // Verify everything works
            if !imdisk_installed() {
                eprintln!("✗ ImDisk not available. Try rebooting and running 'ramdrive setup' again.");
                return Ok(());
            }

            // Quick test: create and destroy a small RAM disk
            println!();
            println!("Testing RAM disk creation...");
            ramdisk_create("64M")?;
            thread::sleep(Duration::from_millis(500));
            ramdisk_destroy()?;

            println!();
            println!("✓ Setup complete! Run 'ramdrive start' to begin.");
        }

        Commands::Start { size } => {
            if !imdisk_installed() {
                eprintln!("ImDisk not installed. Run 'ramdrive setup' first.");
                return Ok(());
            }

            if chrome_is_running() {
                eprintln!("Close Chrome before starting RAMDrive.");
                return Ok(());
            }

            // 1. Restore from persistence or create fresh
            if persist_dir().exists() {
                println!("Found saved snapshot. Restoring...");
                restore_ramdisk(&size)?;
            } else {
                ramdisk_create(&size)?;
            }

            // 2. Copy Chrome profile to RAM disk (if not already there)
            if !profile_on_ramdisk().exists() {
                copy_profile_to_ramdisk()?;
            }

            // 3. Swap Chrome to use RAM disk profile
            swap_profile_to_ramdisk()?;

            println!();
            println!("══ Ready! Launching Chrome... ══");
            launch_chrome()?;

            println!();
            println!("Tip: Run 'ramdrive save' before shutting down to preserve changes.");
            println!("     Run 'ramdrive stop' to save + destroy the RAM disk.");
        }

        Commands::Stop => {
            if chrome_is_running() {
                eprintln!("Close Chrome first.");
                return Ok(());
            }

            // Save to persistent storage
            if ramdisk_exists() {
                println!("Saving RAM disk snapshot...");
                let _ = save_ramdisk();
            }

            // Restore Chrome profile to disk
            println!("Restoring Chrome profile...");
            restore_profile_from_backup()?;

            // Destroy RAM disk
            ramdisk_destroy()?;

            println!("✓ RAMDrive stopped. Profile is back on disk.");
        }

        Commands::Status => {
            show_status()?;
        }

        Commands::Launch => {
            launch_chrome()?;
        }

        Commands::Save => {
            if chrome_is_running() {
                eprintln!("Close Chrome before saving for a consistent snapshot.");
                return Ok(());
            }
            save_ramdisk()?;
        }

        Commands::Restore => {
            if chrome_is_running() {
                eprintln!("Close Chrome first.");
                return Ok(());
            }
            if !persist_dir().exists() {
                eprintln!("No saved snapshot. Run 'ramdrive save' first.");
                return Ok(());
            }
            restore_ramdisk("2G")?;
            swap_profile_to_ramdisk()?;
            println!("✓ Restored. Run 'ramdrive launch' to start Chrome.");
        }
    }

    Ok(())
}
