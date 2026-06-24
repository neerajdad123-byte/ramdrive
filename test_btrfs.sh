#!/bin/bash
# Test btrfs compressed RAM disk in WSL

# Create file in /dev/shm (RAM)
dd if=/dev/zero of=/dev/shm/ramdrive.img bs=1M count=512 2>&1

LOOP=$(losetup -f)
losetup $LOOP /dev/shm/ramdrive.img
echo "Loop device: $LOOP"

mkfs.btrfs -f $LOOP 2>&1 | grep -E '^Device|^Label|^Nodesize|done'

mkdir -p /mnt/ramdrive
mount -o compress=zstd $LOOP /mnt/ramdrive
echo "Mounted with zstd compression"

# Test: write 100MB of zeros (should compress to near-zero)
dd if=/dev/zero of=/mnt/ramdrive/testfile bs=1M count=100 2>&1
echo "Wrote 100MB zeros"
ls -lh /mnt/ramdrive/testfile

# Check actual btrfs usage
btrfs filesystem df /mnt/ramdrive 2>&1 | head -5

# Clean up
umount /mnt/ramdrive
losetup -d $LOOP
rm /dev/shm/ramdrive.img
echo "Cleaned up"
