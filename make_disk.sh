#!/bin/sh
set -eu
KARCH=${KARCH:?}
mkdir -p "assets/$KARCH"
rm -f disk.img
qemu-img create -f raw disk.img 1G
sgdisk -a 1 -n 1:0:0 -t 1:8300 -c 1:root disk.img
START=$(sgdisk -i 1 disk.img | sed -n 's/^First sector: *\([0-9]*\).*/\1/p')
SIZE=$(sgdisk -i 1 disk.img | sed -n 's/^Partition size: *\([0-9]*\).*/\1/p')
rm -rf img_content
mkdir -p img_content/bin
echo "Hello, World" > img_content/helloworld.txt
cp -r "assets/$KARCH/." img_content/bin/
cp assets/doom1.wad img_content/
mke2fs -q -t ext2 -F -L root -b 4096 \
    -E offset=$((START * 512)) \
    -d ./img_content/ disk.img $((SIZE / 8))
rm -rf img_content
