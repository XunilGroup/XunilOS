#!/bin/sh
set -eu
KARCH=${KARCH:?}
mkdir -p "assets/$KARCH"
rm -f disk.img part.img
qemu-img create -f raw disk.img 1G
sgdisk -a 1 -n 1:0:0 -t 1:8300 -c 1:root disk.img
START=$(sgdisk -i 1 disk.img | sed -n 's/^First sector: *\([0-9]*\).*/\1/p')
SIZE=$(sgdisk -i 1 disk.img | sed -n 's/^Partition size: *\([0-9]*\).*/\1/p')
rm -rf img_content
mkdir -p img_content/bin
echo "Hello, World" > img_content/helloworld.txt
cp -r "assets/$KARCH/." img_content/bin/
cp assets/doom1.wad img_content/
truncate -s $((SIZE * 512)) part.img
mke2fs -q -t ext2 -F -L root -d ./img_content/ part.img
dd if=part.img of=disk.img bs=512 seek="$START" conv=notrunc status=none
rm -f part.img
rm -r img_content/
