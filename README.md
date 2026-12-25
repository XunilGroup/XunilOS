# XunilOS
XunilOS is a hobby OS made from scratch in Rust, from kernel to userspace. The repo is based on the limine-rust-template.

I made this because i wanted to challenge myself. It is my second Rust project, and a big up from the previous one.
There are a ton of hobby OSes around, and i am not trying to compete with them, instead i just wanted to make my own and learn memory management, and how everything works from hardware to userspace binaries.

# Screenshot
![Demo image](./demo.png)

## Disclaimer
- **There is no ISO**, since the kernel does not support the iso9660 FS. Instead, .img raw disk image files are used.
- **To boot it, the simplest way is to use `build_and_run.sh`**, which builds the .img file and runs it with the appropriate command, if you have QEMU, Rust and other utilities installed. This is tested and does work.
- **You can also use other software than QEMU by attaching the raw disk itself and booting it**. I do not guarantee it will work, but it should.
- On real hardware, **booting is supported ONLY through the USB root hub** (Hubs are unsupported), and **there is no USB HID support**, so you will get to the desktop but you cannot move the mouse or type on the keyboard (you can add a launch of doomgeneric/shell/badapple to init if you want to test the apps there).

## How to run
On Windows/MacOS, use the advanced steps.

#### Linux Quickstart
Requirements:
- Nightly Rust (install using rustup or your package manager)
- QEMU with the architecture you want installed
- a modern GCC compiler and headers (if the `KARCH` doesn't match your architecture, then you need the cross compiler)
- support for KVM acceleration on the host machine (turn hardware acceleration on in the BIOS, and make sure `/dev/kvm` exists on Linux)
- From the package manager (the names may differ on your distro): 
  - `gdisk` for creating GPT paritition tables
  - `dosfstools` for FAT32
  - `mtools` for writing into raw FAT
  - `e2fsprogs` for managing EXT2/FAT

- **Use the `build_and_run.sh` script**, which builds all the apps, the OS, makes the .img raw disk image, and then runs it with QEMU. **It requires you to define the `KARCH` environment variable which must be `x86_64` or `aarch64`** (only supported).

#### Advanced (bring your own VM)
I do not guarantee this will work with all setups or VMs.
**Use the .img raw disk image from the release and attach it to a VM**. Make sure the VM has some sort of PS/2 input emulation so keyboard/mouse works.

#### Advanced (build yourself)
Use Rust to build each rust app, and use the Makefile for doomgeneric and helloworld. After that, package it into a .raw disk image, with a boot partition containing Limine and the kernel and marked as bootable, an ext2 partition (named `boot`, lowercase) which contains the `init` binary at root, and the application binaries at a directory named `bin`. Add another partition (named `root`, lowercase) containg the doom1.wad, and if you want, any other data files you want to read/write (`make_image.sh` adds a `helloworld.txt`).

# Features

## Kernel
- x86_64 IDT, GDT, interrupts, kernel heap, PS2 mouse/keyboard, paging, syscalls and usermode.
- aarch64 kernel heap, paging, interrupts, syscalls, usermode
- PS2 keyboard/mouse on x86_64, virtio-input on aarch64
- VFS with mounts
- PCI support on x86_64
- AHCI/NVMe/USB Mass Storage support on x86_64
- virtio-block support on aarch64
- ext2 read/write support
- GPT read support
- Round-Robin scheduler
- ELF64 ET_EXEC and ET_DYN loading, verifying and running support
- IPC with granular permissions (read, write, manage)
- basic (and insecure) SHM support
- Limine bootloader
- Framebuffer and serial support
- Timing support based on IRQ
- Per-process address space, kernel & user stack
- Copy to and from userspace

## Apps
- doomgeneric: Doom ported to XunilOS. Isn't as easy, as i am using Rust and had to write my own libc stub.
- badapple: Grayscale Bad Apple by using numbers to represent shades of gray. Pretty easy, but this is the only place where I also used Python.
- shell: simplest "shell" possible
- helloworld: just prints helloworld to serial

## Init
- Desktop-like experience
- Window Management (close and minimize)
- Start menu to open applications
- BMP background
- Mouse support with a BMP image
- Dock where you can see currently open applications which can be minimized or unminimized

## Libxunil (libc stub)
- Basic functions of C (printf, strlen, etc)
- File I\O, IPC, time
- Input reading from Window Management
- SHM
- User Heap
- Window management
- IPC support
- XunilOS-native Syscalls (Linux compat comes later)
- Primitives, Framebuffer and font rendering

## Mirrors

[![Forgejo](https://img.shields.io/badge/Forgejo-git.csd4ni3l.hu-1e90ff)](https://git.csd4ni3l.hu/XunilGroup/XunilOS)
[![GitHub](https://img.shields.io/badge/GitHub-github.com-181717)](https://github.com/XunilGroup/XunilOS)
[![Codeberg](https://img.shields.io/badge/Codeberg-codeberg.org-2185D0)](https://codeberg.org/XunilGroup/XunilOS)
