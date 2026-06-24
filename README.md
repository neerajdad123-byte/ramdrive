# RAMDrive

Compressed RAM disk for Chrome — faster browsing with transparent compression.

Chrome's profile and cache live on a **btrfs + zstd compressed RAM disk** in WSL2. Files are compressed in RAM and decompressed on-the-fly when Chrome reads them. Chrome runs natively on your Windows desktop via WSLg — zero changes to how you use it.

## How it works

```
┌──────────────────────────────────┐
│  Chrome (WSLg → Windows desktop) │
└──────────┬───────────────────────┘
           │ reads/writes normally
    ┌──────▼──────────┐
    │  btrfs + zstd    │  ← compressed RAM disk
    │  /mnt/ramdrive   │     transparent compression
    └──────┬──────────┘
           │ loop device
    ┌──────▼──────────┐
    │  /dev/shm        │  ← RAM-backed tmpfs
    │  (System RAM)    │
    └─────────────────┘
```

## Performance

Benchmarked on WSL2 (Ubuntu, Intel i7-13650HX):

| Metric | Speed |
|--------|-------|
| Write (compressible) | **4.3 GB/s** |
| Write (random) | **542 MB/s** |
| Read | **7.9 GB/s** |
| 100 MB zeros → actual storage | **~0 MB** (compressed) |

## Quick Start

```bash
# 1. Install dependencies (one time)
sudo bash ramdrive-wsl.sh setup

# 2. Start — creates RAM disk, moves Chrome profile, launches Chrome
sudo bash ramdrive-wsl.sh start

# 3. Check status
bash ramdrive-wsl.sh status

# 4. Before shutting down — save + stop
sudo bash ramdrive-wsl.sh stop
```

## Commands

| Command | What it does |
|---------|-------------|
| `setup` | Install btrfs-progs + test RAM disk |
| `start` | Create RAM disk + move profile + launch Chrome |
| `stop` | Save snapshot + restore profile + destroy RAM disk |
| `save` | Snapshot RAM disk to persistent storage |
| `restore` | Restore from saved snapshot |
| `status` | Show RAM disk, Chrome, and profile status |
| `benchmark` | Test read/write speed and compression ratio |

## Custom size

```bash
RAMDRIVE_SIZE=4096 sudo -E bash ramdrive-wsl.sh start   # 4GB disk
```

## Requirements

- Windows 10/11 with WSL2
- Ubuntu in WSL (with WSLg for GUI)
- 4+ GB free RAM (2 GB default; configurable)

## Windows version

The Rust CLI (`src/main.rs`) provides ImDisk-based RAM disk on native Windows. Requires ImDisk Toolkit.

```bash
cargo build --release
./target/release/ramdrive.exe setup
./target/release/ramdrive.exe start
```
