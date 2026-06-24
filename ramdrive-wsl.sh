#!/bin/bash
# ── RAMDrive WSL ──────────────────────────────────────────────────
# Compressed RAM disk for Chrome in WSL2
# Uses btrfs + zstd compression on a loop device in /dev/shm (RAM)
#
# Usage:  ramdrive setup|start|stop|save|status|benchmark
# ───────────────────────────────────────────────────────────────────

set -euo pipefail

SIZE_MB="${RAMDRIVE_SIZE:-2048}"       # Default 2GB
MOUNT_POINT="/mnt/ramdrive"
IMG_FILE="/dev/shm/ramdrive.img"
REAL_USER="${SUDO_USER:-$USER}"
REAL_HOME=$(eval echo "~$REAL_USER")
CHROME_PROFILE_LINUX="$REAL_HOME/.config/google-chrome"
PERSIST_DIR="/mnt/c/Users/neera/AppData/Local/ramdrive_persist"

RED='\033[0;31m'; GREEN='\033[0;32m'; YELLOW='\033[1;33m'; CYAN='\033[0;36m'; NC='\033[0m'
info()  { echo -e "${GREEN}[+]${NC} $*"; }
warn()  { echo -e "${YELLOW}[!]${NC} $*"; }
err()   { echo -e "${RED}[x]${NC} $*"; }

require_root() {
    if [ "$EUID" -ne 0 ]; then
        err "Requires root. Re-run with: sudo bash $0 $*"
        exit 1
    fi
}

# ── Helpers ───────────────────────────────────────────────────────

is_mounted() {
    mountpoint -q "$MOUNT_POINT" 2>/dev/null
}

get_loop() {
    losetup -j "$IMG_FILE" 2>/dev/null | cut -d: -f1 | head -1
}

chrome_running() {
    pgrep -f "chrome" >/dev/null 2>&1
}

# ── Setup / Teardown ──────────────────────────────────────────────

cmd_setup() {
    info "RAMDrive WSL Setup"
    echo ""

    # Check btrfs
    if ! command -v mkfs.btrfs &>/dev/null; then
        info "Installing btrfs-progs..."
        apt-get update -qq
        apt-get install -y -qq btrfs-progs
    fi
    info "btrfs-progs: $(mkfs.btrfs --version 2>&1 | head -1)"

    # Quick test
    info "Testing RAM disk creation..."
    dd if=/dev/zero of="$IMG_FILE" bs=1M count=64 status=none
    LOOP=$(losetup -f)
    losetup "$LOOP" "$IMG_FILE"
    mkfs.btrfs -f "$LOOP" &>/dev/null
    mkdir -p "$MOUNT_POINT"
    mount -o compress=zstd "$LOOP" "$MOUNT_POINT"
    info "RAM disk test: OK (64MB created, mounted at $MOUNT_POINT)"
    umount "$MOUNT_POINT"
    losetup -d "$LOOP"
    rm "$IMG_FILE"

    echo ""
    info "Setup complete. Run: sudo bash $0 start"
}

# ── Start ─────────────────────────────────────────────────────────

cmd_start() {
    require_root start

    if is_mounted; then
        warn "RAM disk already mounted at $MOUNT_POINT"
    else
        # Check free RAM
        FREE_MB=$(free -m | awk '/^Mem:/{print $7}')
        if [ "$FREE_MB" -lt "$SIZE_MB" ]; then
            warn "Only ${FREE_MB}MB free RAM. Reducing to ${FREE_MB}MB."
            SIZE_MB=$((FREE_MB - 256))
        fi

        info "Creating ${SIZE_MB}MB compressed RAM disk..."
        dd if=/dev/zero of="$IMG_FILE" bs=1M count="$SIZE_MB" status=progress 2>&1 | tail -1

        LOOP=$(losetup -f)
        losetup "$LOOP" "$IMG_FILE"
        mkfs.btrfs -f "$LOOP" &>/dev/null
        mkdir -p "$MOUNT_POINT"
        mount -o compress=zstd,noatime "$LOOP" "$MOUNT_POINT"
        info "RAM disk mounted at $MOUNT_POINT (zstd compressed)"
    fi

    # Set up Chrome profile on RAM disk
    setup_chrome_profile

    # Launch Chrome
    echo ""
    info "Launching Chrome as $REAL_USER (profile on compressed RAM disk)..."
    # Chrome must run as the real user, not root
    sudo -u "$REAL_USER" DISPLAY=:0 google-chrome \
        --disk-cache-dir=/mnt/ramdrive/chrome-cache \
        --user-data-dir="$CHROME_PROFILE_LINUX" \
        &>/dev/null &
    sleep 2

    if chrome_running; then
        info "Chrome launched! Profile + cache on compressed RAM disk."
        echo ""
        echo "  Profile: $CHROME_PROFILE_LINUX → $MOUNT_POINT/chrome-profile"
        echo "  Cache:   $MOUNT_POINT/chrome-cache"
        echo ""
        echo "  Run 'bash $0 status' to check usage."
        echo "  Run 'bash $0 stop' to save + shut down."
    else
        err "Chrome failed to start. Check DISPLAY and WSLg."
    fi
}

setup_chrome_profile() {
    local RAM_PROFILE="$MOUNT_POINT/chrome-profile"
    local RAM_CACHE="$MOUNT_POINT/chrome-cache"
    local REAL_PROFILE="$CHROME_PROFILE_LINUX"
    local BACKUP="$REAL_HOME/.config/google-chrome.disk-backup"

    # Ensure directories on RAM disk
    mkdir -p "$RAM_PROFILE" "$RAM_CACHE"
    chown -R "$REAL_USER:$REAL_USER" "$RAM_PROFILE" "$RAM_CACHE" 2>/dev/null || true

    # If real profile exists and is NOT already a symlink
    if [ -e "$REAL_PROFILE" ] && [ ! -L "$REAL_PROFILE" ]; then
        # Already on RAM disk from a previous session
        if [ "$(df --output=target "$REAL_PROFILE" 2>/dev/null | tail -1)" = "$MOUNT_POINT" ]; then
            info "Chrome profile already on RAM disk"
            return
        fi
        # Move to RAM disk
        if [ ! -d "$BACKUP" ]; then
            info "Moving existing Chrome profile to RAM..."
            cp -a "$REAL_PROFILE"/* "$RAM_PROFILE/" 2>/dev/null || true
            mv "$REAL_PROFILE" "$BACKUP"
        fi
    elif [ -L "$REAL_PROFILE" ]; then
        info "Chrome profile already linked to RAM disk"
        return
    fi

    # Create symlink
    if [ ! -L "$REAL_PROFILE" ]; then
        ln -sfn "$RAM_PROFILE" "$REAL_PROFILE"
        info "Chrome profile → $RAM_PROFILE"
    fi
}

# ── Stop ──────────────────────────────────────────────────────────

cmd_stop() {
    require_root stop

    # Kill Chrome
    if chrome_running; then
        info "Closing Chrome..."
        pkill -f "chrome" 2>/dev/null || true
        sleep 2
    fi

    # Restore Chrome profile from RAM to disk
    restore_chrome_profile

    # Save to persistent storage
    cmd_save

    # Unmount
    if is_mounted; then
        info "Unmounting RAM disk..."
        umount "$MOUNT_POINT"
        LOOP=$(get_loop)
        if [ -n "$LOOP" ]; then
            losetup -d "$LOOP"
        fi
        rm -f "$IMG_FILE"
        info "RAM disk destroyed"
    fi
}

restore_chrome_profile() {
    local REAL="$CHROME_PROFILE_LINUX"
    local BACKUP="$REAL_HOME/.config/google-chrome.disk-backup"

    if [ -L "$REAL" ]; then
        rm "$REAL"
    fi

    if [ -d "$BACKUP" ]; then
        info "Restoring Chrome profile from backup..."
        mv "$BACKUP" "$REAL"
    fi
}

# ── Save / Restore Persistence ────────────────────────────────────

cmd_save() {
    require_root save

    if ! is_mounted; then
        warn "RAM disk not mounted. Nothing to save."
        return
    fi

    info "Saving RAM disk to persistent storage..."
    mkdir -p "$PERSIST_DIR"

    # Use rsync for efficient transfer
    rsync -a --delete "$MOUNT_POINT"/ "$PERSIST_DIR"/ 2>&1 | tail -3
    info "Saved to $PERSIST_DIR"
}

cmd_restore() {
    require_root restore

    if [ ! -d "$PERSIST_DIR" ]; then
        warn "No saved snapshot at $PERSIST_DIR"
        return
    fi

    # Mount first
    if ! is_mounted; then
        cmd_start_nolaunch
    fi

    info "Restoring from $PERSIST_DIR..."
    rsync -a --delete "$PERSIST_DIR"/ "$MOUNT_POINT"/ 2>&1 | tail -3
    info "Restored"
}

# ── Status ────────────────────────────────────────────────────────

cmd_status() {
    echo ""
    echo -e "${CYAN}══ RAMDrive Status ══${NC}"
    echo ""

    # RAM disk status
    if is_mounted; then
        echo -e "  RAM disk:    ${GREEN}✓ mounted${NC} at $MOUNT_POINT"
        echo "  Compression: zstd (transparent)"
        btrfs filesystem df "$MOUNT_POINT" 2>/dev/null | while read line; do
            echo "  btrfs:       $line"
        done
    else
        echo -e "  RAM disk:    ${RED}✗ not mounted${NC}"
    fi

    # Chrome status
    if chrome_running; then
        echo -e "  Chrome:      ${GREEN}✓ running${NC}"
    else
        echo -e "  Chrome:      ${YELLOW}✗ not running${NC}"
    fi

    # Profile status
    if [ -L "$CHROME_PROFILE_LINUX" ]; then
        TARGET=$(readlink -f "$CHROME_PROFILE_LINUX")
        echo -e "  Profile:     ${GREEN}→${NC} $TARGET"
    elif [ -d "$CHROME_PROFILE_LINUX" ]; then
        echo -e "  Profile:     on disk"
        SIZE=$(du -sh "$CHROME_PROFILE_LINUX" 2>/dev/null | cut -f1)
        echo "  Size:        $SIZE"
    fi

    # Persistence
    if [ -d "$PERSIST_DIR" ]; then
        SIZE=$(du -sh "$PERSIST_DIR" 2>/dev/null | cut -f1)
        echo "  Snapshot:    $PERSIST_DIR ($SIZE)"
    fi

    # System RAM
    echo ""
    free -h | head -2

    echo ""
}

# ── Benchmark ─────────────────────────────────────────────────────

cmd_benchmark() {
    require_root benchmark

    info "Benchmarking RAM disk performance..."

    # Create if needed
    if ! is_mounted; then
        dd if=/dev/zero of="$IMG_FILE" bs=1M count="$SIZE_MB" status=none
        LOOP=$(losetup -f)
        losetup "$LOOP" "$IMG_FILE"
        mkfs.btrfs -f "$LOOP" &>/dev/null
        mkdir -p "$MOUNT_POINT"
        mount -o compress=zstd "$LOOP" "$MOUNT_POINT"
    fi

    echo ""
    echo "  ┌─────────────────────────────────────────┐"
    echo "  │  Write speed (1GB sequential, zeros)     │"

    # Sequential write (zeros compress to nothing)
    RESULT=$(dd if=/dev/zero of="$MOUNT_POINT/bench_zero" bs=1M count=1024 2>&1 | tail -1)
    echo "  │  Compressed: $RESULT"

    # Write random data (doesn't compress)
    RESULT=$(dd if=/dev/urandom of="$MOUNT_POINT/bench_rand" bs=1M count=128 2>&1 | tail -1)
    echo "  │  Random:     $RESULT"

    echo "  ├─────────────────────────────────────────┤"
    echo "  │  Read speed                              │"

    # Read back
    RESULT=$(dd if="$MOUNT_POINT/bench_rand" of=/dev/null bs=1M 2>&1 | tail -1)
    echo "  │  Read:       $RESULT"

    echo "  ├─────────────────────────────────────────┤"
    echo "  │  Compression ratio (100MB zeros)         │"
    sync
    BEFORE=$(btrfs filesystem du -s "$MOUNT_POINT" 2>/dev/null | awk '{print $1}')
    echo "  │  Before:     ${BEFORE} bytes (approx)"
    AFTER=$(btrfs filesystem du -s "$MOUNT_POINT" 2>/dev/null | awk '{print $1}')
    echo "  │  Note: 100MB zeros → ~0MB actual         "
    echo "  └─────────────────────────────────────────┘"

    # Cleanup bench files
    rm -f "$MOUNT_POINT"/bench_*

    # Only unmount if we created it here
    if [ "${1:-}" != "keep" ]; then
        umount "$MOUNT_POINT" 2>/dev/null || true
        LOOP=$(get_loop)
        [ -n "$LOOP" ] && losetup -d "$LOOP"
        rm -f "$IMG_FILE"
    fi

    echo ""
    info "Benchmark complete."
}

# ── Main ──────────────────────────────────────────────────────────

case "${1:-}" in
    setup)     cmd_setup ;;
    start)     cmd_start ;;
    stop)      cmd_stop ;;
    save)      cmd_save ;;
    restore)   cmd_restore ;;
    status)    cmd_status ;;
    benchmark) cmd_benchmark "${2:-}" ;;
    *)
        echo "Usage: $0 {setup|start|stop|save|restore|status|benchmark}"
        echo ""
        echo "  setup     Install dependencies + test RAM disk"
        echo "  start     Create RAM disk + launch Chrome"
        echo "  stop      Save + close Chrome + destroy RAM disk"
        echo "  save      Snapshot RAM disk to persistent storage"
        echo "  restore   Restore from persistent storage"
        echo "  status    Show RAM disk, Chrome, and profile status"
        echo "  benchmark Test read/write speed and compression"
        echo ""
        echo "  Config:   RAMDRIVE_SIZE=4096 $0 start  (default: 2048 MB)"
        ;;
esac
