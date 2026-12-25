#!/usr/bin/env python3
"""Runs the Intel programs that build_packages.sh and build_programs.sh built on macOS 13 and compares their
answers with the ones this Mac gives.

usage: macos_13.py PROGRAMS_DIR PACKAGES_DIR WORK_DIR, on an Intel Mac with QEMU on PATH.

No hosted Mac offers macOS 13 any more. This starts Apple's macOS 13 recovery system in a virtual machine,
opens its Terminal with the keyboard, and runs macos_13_guest.sh from a second disk, which then powers the
machine off. Recovery has no GPU, so video and Metal stay untested."""
import pathlib, plistlib, re, shutil, socket, subprocess, sys, time

LOADER = "https://github.com/kholia/OSX-KVM"
LOADER_COMMIT = "4c378a4b5e0b219783683012bec680325eb40719"
HERE = pathlib.Path(__file__).resolve().parent
BLOOD = HERE.parents[1]
MONITOR = 4444
KEYS = {" ": "spc", "/": "slash", ".": "dot", "_": "shift-minus"}
SCRIPTED = ("hid", "protocol", "platform")


def run(*command, **options):
    return subprocess.run([str(part) for part in command], check=True, **options)


def server(work):
    """The HTTP server base's comparison uses, and its port."""
    process = subprocess.Popen([sys.executable, "-I", BLOOD / "base/parity/server.py", work / "requests.log"], stdout=subprocess.PIPE, text=True)
    return process, process.stdout.readline().strip()


def make_disk(programs, packages, work, port):
    """A disk with the programs, their input, and what they answer here."""
    disk = work / "TEST"
    for name in ("in", "want", "tmp"):
        (disk / name).mkdir(parents=True)
    shutil.copytree(programs, disk / "programs")
    shutil.copytree(packages, disk / "packages")
    for program in [*disk.glob("programs/*"), *disk.glob("packages/*")]:
        program.chmod(0o755)
    for name in SCRIPTED:
        # The comparison script makes the input; this stand-in for the Rust program keeps it.
        keep = work / f"keep-{name}"
        keep.write_text(f'#!/bin/bash\ntee "{disk}/in/{name}" | "{disk}/packages/{name}"\n')
        keep.chmod(0o755)
        subprocess.run([sys.executable, BLOOD / name / "parity/compare.py", keep, disk / "packages" / name], stdout=subprocess.DEVNULL)
    sys.path.insert(0, str(HERE))
    from compare_core import lines
    (disk / "in/core").write_text("".join(line + "\n" for line in lines()))
    # Sound devices belong to the machine, and the event that stats-toggle sends may come before or after its reply.
    asked = [line for line in (HERE / "streamer_commands.jsonl").read_text().splitlines() if "audioDevices" not in line and "stats-toggle" not in line]
    (disk / "in/streamer").write_text("\n".join(asked) + "\n")
    (disk / "in/url").write_text(f"http://10.0.2.2:{port}\n")
    shutil.copy(HERE / "macos_13_guest.sh", disk / "run.sh")
    run("bash", disk / "run.sh", f"http://127.0.0.1:{port}", cwd=disk)
    (disk / "want").rmdir()
    (disk / "got").rename(disk / "want")
    # hdiutil fails now and then on hosted Macs, because something else is looking at the new disk.
    run("bash", "-c", 'for n in 1 2 3 4; do "$@" && exit; sleep 10; done; exit 1', "-", "hdiutil", "create", "-ov", "-srcfolder", disk, "-fs", "HFS+", "-volname", "TEST", "-format", "UDRW", "-size", "400m", "-layout", "GPTSPUD", work / "test.dmg")
    run("hdiutil", "convert", "-quiet", work / "test.dmg", "-format", "UDTO", "-o", work / "test")


def skip_menu(loader, disk, work):
    """Makes the boot loader start macOS at once. Its menu does not take keys reliably."""
    run("qemu-img", "convert", "-O", "raw", loader, disk)
    with disk.open("rb") as raw:
        raw.seek(1024 + 32)  # Where the first entry of the partition table says that its partition starts.
        partition = f"{disk}@@{int.from_bytes(raw.read(8), 'little') * 512}"
    run("mcopy", "-n", "-i", partition, "::/EFI/OC/config.plist", work / "config.plist")
    config = plistlib.loads((work / "config.plist").read_bytes())
    config["Misc"]["Boot"]["ShowPicker"] = False
    config["Misc"]["Security"]["ScanPolicy"] = 0x10303  # Only Apple's file systems on SATA disks, so not the loader itself.
    (work / "config.plist").write_bytes(plistlib.dumps(config))
    run("mcopy", "-o", "-i", partition, work / "config.plist", "::/EFI/OC/config.plist")


def start(work):
    vm = work / "vm"
    run("git", "clone", "--quiet", LOADER, vm)
    run("git", "checkout", "--quiet", LOADER_COMMIT, cwd=vm)
    run(sys.executable, "fetch-macOS-v2.py", "-s", "ventura", cwd=vm, stdout=subprocess.DEVNULL)
    run("hdiutil", "convert", "-quiet", "BaseSystem.dmg", "-format", "UDTO", "-o", "BaseSystem", cwd=vm)
    skip_menu(vm / "OpenCore/OpenCore.qcow2", work / "loader.raw", work)
    key = re.search(r'osk="([^"]+)"', (vm / "OpenCore-Boot.sh").read_text()).group(1)
    disks = [("loader", "raw", "../loader.raw", "on"), ("system", "raw", "BaseSystem.cdr", "on"), ("test", "raw", "../test.cdr", "off")]
    arguments = ["-accel", "hvf", "-m", "6144", "-smp", "4,cores=4,sockets=1", "-machine", "q35", "-cpu", "host,vendor=GenuineIntel,vmware-cpuid-freq=on",
                 "-device", "qemu-xhci,id=xhci", "-device", "usb-kbd,bus=xhci.0", "-device", "usb-tablet,bus=xhci.0",
                 "-device", f"isa-applesmc,osk={key}", "-smbios", "type=2", "-device", "ich9-ahci,id=sata",
                 "-drive", "if=pflash,format=raw,readonly=on,file=OVMF_CODE_4M.fd", "-drive", "if=pflash,format=raw,file=OVMF_VARS-1920x1080.fd",
                 "-netdev", "user,id=net0", "-device", "virtio-net-pci,netdev=net0", "-device", "vmware-svga", "-display", "none",
                 "-monitor", f"tcp:127.0.0.1:{MONITOR},server,nowait"]
    for slot, (name, form, file, snapshot) in enumerate(disks, 2):
        arguments += ["-drive", f"id={name},if=none,format={form},snapshot={snapshot},file={file}", "-device", f"ide-hd,bus=sata.{slot},drive={name}"]
    return subprocess.Popen(["qemu-system-x86_64", *arguments], cwd=vm)


def tell(*commands):
    for command in commands:
        with socket.create_connection(("127.0.0.1", MONITOR), 10) as monitor:
            monitor.sendall(command.encode() + b"\n")
            time.sleep(0.15)


class Screen:
    def __init__(self, work):
        file = work / "screen.ppm"
        tell(f"screendump {file}")
        time.sleep(1.5)
        header = re.match(rb"P6\s+(\d+)\s+(\d+)\s+255\s", data := file.read_bytes())
        self.width, self.pixels = int(header.group(1)), data[header.end():]
        self.save = lambda name: subprocess.run(["sips", "-s", "format", "png", file, "--out", work / "screens" / f"{name}.png"], stdout=subprocess.DEVNULL)

    def is_gray(self, level, *points):
        """Whether these places of the 1280 by 800 screen have this shade of gray."""
        return all(self.pixels[(y * self.width + x) * 3:][:3] == bytes([level] * 3) for x, y in points)


def drive(machine, work):
    """Waits for recovery, runs run.sh in its Terminal, and waits until the machine powers off."""
    (work / "screens").mkdir()
    begin = time.time()
    before = b""
    while time.time() - begin < 30 * 60:
        time.sleep(5)
        try:
            screen = Screen(work)
            if screen.pixels != before:
                before = screen.pixels
                screen.save(f"{time.time() - begin:04.0f}")
            if screen.is_gray(30, (300, 300), (500, 200), (100, 400)):  # Terminal's window.
                tell(*(f"sendkey {KEYS.get(letter, letter if letter.islower() else f'shift-{letter.lower()}')}" for letter in "bash /Volumes/TEST/run.sh"), "sendkey ret")
                machine.wait(120)
            elif screen.is_gray(32, (700, 5), (1240, 20)):  # The menu bar of recovery.
                tell("sendkey shift-meta_l-t")
                time.sleep(20)
        except subprocess.TimeoutExpired:
            pass
        except OSError:  # The machine is gone, or not up yet.
            time.sleep(3)
        if machine.poll() is not None:
            print(f"macOS 13 finished after {time.time() - begin:.0f} s")
            return True
    machine.kill()
    return False


def answers(file):
    """The lines of `file`, without what differs between any two machines."""
    text = file.read_text(errors="replace").replace("10.0.2.2", "127.0.0.1")
    text = re.sub(r'"processId":\d+', '"processId":0', text)
    # base's test "away" follows a redirect to localhost, where the virtual machine has no server.
    return [line for line in text.splitlines() if not line.startswith("away: ")]


def compare(work):
    mount = work / "mounted"
    mount.mkdir()
    run("hdiutil", "attach", "-quiet", "-readonly", "-nobrowse", "-imagekey", "diskimage-class=CRawDiskImage", "-mountpoint", mount, work / "test.cdr")
    if not (mount / "got").exists():
        sys.exit(f"macOS 13 never ran run.sh; {work}/screens shows what it did")
    shutil.copytree(mount / "got", work / "got")
    print((work / "got/log").read_text())
    same = True
    for want in sorted((work / "TEST/want").iterdir()):
        if want.name == "log":
            continue
        ours, theirs = answers(want), answers(work / "got" / want.name)
        different = [pair for pair in zip(ours, theirs) if pair[0] != pair[1]]
        print(f"{want.name}: {len(ours)} lines here, {len(theirs)} on macOS 13, {len(different)} differ")
        for mine, other in different[:12]:
            print(f"  here     {mine[:300]}\n  macOS 13 {other[:300]}")
        same &= not different and len(ours) == len(theirs)
    return same


def main():
    programs, packages, work = (pathlib.Path(argument).resolve() for argument in sys.argv[1:4])
    work.mkdir(parents=True)
    http, port = server(work)
    try:
        make_disk(programs, packages, work, port)
        machine = start(work)
        if not drive(machine, work):
            sys.exit(f"macOS 13 did not finish; {work}/screens shows where it was")
    finally:
        http.kill()
    sys.exit(not compare(work))


main()
