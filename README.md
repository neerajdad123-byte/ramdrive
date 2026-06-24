# RAMDrive

Compressed RAM disk for Chrome — faster browsing with transparent compression.

Chrome's profile and cache live in a RAM disk with **NTFS transparent compression**. Data is compressed when idle, decompressed on-the-fly when Chrome reads it. Chrome sees a normal filesystem — zero changes to how you use it.

## How it works

```
┌──────────────────────────────┐
│  Chrome (reads/writes normally)  │
└──────────┬───────────────────┘
           │
    ┌──────▼──────┐
    │  NTFS (R:)   │  ← RAM disk with transparent compression
    │  compressed  │     Files compressed in RAM, decompressed on read
    └──────┬──────┘
           │
    ┌──────▼──────┐
    │  ImDisk      │  ← RAM disk driver (installed automatically)
    │  (System RAM) │
    └─────────────┘
```

## Features

- **Transparent compression** — NTFS compresses data in RAM; Chrome never knows
- **Auto-install** — `ramdrive setup` downloads and installs ImDisk
- **Persistence** — `ramdrive save` snapshots RAM disk to SSD; `ramdrive start` restores it
- **Normal browsing** — Chrome works exactly the same, just faster

## Quick Start

```powershell
# 1. Install (admin terminal, one time)
ramdrive setup

# 2. Start — creates RAM disk, copies Chrome profile, launches Chrome
ramdrive start

# 3. Before shutting down — save your session
ramdrive save

# 4. Stop — save + restore Chrome profile to disk + destroy RAM disk
ramdrive stop
```

## Commands

| Command | What it does |
|---------|-------------|
| `ramdrive setup` | Install ImDisk driver (one-time) |
| `ramdrive start` | Create RAM disk + copy profile + launch Chrome |
| `ramdrive stop` | Save snapshot + restore profile + destroy RAM disk |
| `ramdrive save` | Snapshot RAM disk to persistent storage |
| `ramdrive restore` | Restore from saved snapshot |
| `ramdrive launch` | Launch Chrome using RAM disk profile |
| `ramdrive status` | Show RAM disk, Chrome, and profile status |

## Requirements

- Windows 10 or 11
- 4+ GB RAM (2 GB default RAM disk; configurable with `--size`)
- Administrative privileges (for ImDisk driver)

## Build from source

```bash
cargo build --release
```

The binary will be at `target/release/ramdrive.exe`.
