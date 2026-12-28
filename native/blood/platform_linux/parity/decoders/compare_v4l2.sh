#!/bin/bash
# Compares the Rust and the Blood V4L2 code on the kernel's test drivers, in a virtual machine.
# Usage: compare_v4l2.sh KERNEL RUST BLOOD [DAMAGED_STREAMS]
#
# KERNEL holds Ubuntu's linux-image-unsigned, linux-modules, linux-modules-extra and linux-headers packages
# of one version, all unpacked there with `dpkg-deb -x`. Needs qemu-system-x86, busybox-static, v4l-utils,
# cpio, zstd, curl, ffmpeg and a compiler, but no KVM.
#
# `vicodec` is a stateful decoder like the Raspberry Pi's, except that it speaks FWHT. The copy built here
# calls that H.264 and is otherwise the kernel's own. `visl` stands in for request API decoders.
set -euo pipefail
kernel=$(realpath "$1"); rust=$(realpath "$2"); blood=$(realpath "$3"); damaged=${4:-80}
here=$(cd "$(dirname "$0")" && pwd)
version=$(basename "$kernel"/lib/modules/*)
work=$(mktemp -d); trap 'rm -rf "$work"' EXIT

mkdir "$work/vicodec"; cd "$work/vicodec"
source=https://raw.githubusercontent.com/torvalds/linux/v${version%%.0-*}/drivers/media/test-drivers/vicodec
for file in vicodec-core.c codec-fwht.c codec-fwht.h codec-v4l2-fwht.c codec-v4l2-fwht.h; do curl -sfO "$source/$file"; done
sed -i -E 's/V4L2_PIX_FMT_FWHT\b/V4L2_PIX_FMT_H264/g' ./*.c
printf 'obj-m := vicodec.o\nvicodec-objs := vicodec-core.o codec-fwht.o codec-v4l2-fwht.o\n' > Makefile
make -s -C "$kernel/usr/src/linux-headers-$version" M="$PWD" modules > ../build.log 2>&1 || { cat ../build.log; exit 1; }

root=$work/root; mkdir -p "$root"/{bin,modules,dev,proc,sys,work}
media=$kernel/lib/modules/$version/kernel/drivers/media
order="mc videodev videobuf2-common videobuf2-memops videobuf2-v4l2 videobuf2-vmalloc v4l2-mem2mem v4l2-tpg"
for module in $order visl; do zstd -dqf "$(find "$media" -name "$module.ko.zst")" -o "$root/modules/$module.ko"; done
cp vicodec.ko "$root/modules/"
cp "$(command -v busybox)" "$(command -v v4l2-ctl)" "$root/bin/"; cp "$rust" "$root/bin/rust"; cp "$blood" "$root/bin/blood"
for program in v4l2-ctl rust blood; do ldd "$root/bin/$program" | grep -o '/[^ ]*'; done | sort -u |
    while read -r library; do install -D "$(realpath "$library")" "$root$library"; done
cat > "$root/init" <<END
#!/bin/busybox sh
/bin/busybox --install -s /bin
export PATH=/bin
mount -t proc proc /proc; mount -t sysfs sys /sys; mount -t devtmpfs dev /dev
for m in $order; do insmod /modules/\$m.ko; done
cd /work; tar xf /dev/vda; mkdir out
sh ./job.sh > out/log 2>&1; dmesg > out/dmesg
tar cf /dev/vdb out; sync; poweroff -f
END
chmod +x "$root/init"
(cd "$root" && find . | cpio -o -H newc --quiet | gzip -1) > "$work/initrd"

# Runs job.sh of a directory in the machine and leaves what it wrote in the directory's out.
machine() {
    rm -f "$work/out.tar"; tar cf "$work/in.tar" -C "$1" .; truncate -s %1M "$work/in.tar"; truncate -s 256M "$work/out.tar"
    timeout 1800 qemu-system-x86_64 -machine q35 -accel tcg,thread=multi -cpu max -smp 2 -m 2G -nographic -no-reboot \
        -kernel "$kernel/boot/vmlinuz-$version" -initrd "$work/initrd" -append "console=ttyS0 panic=-1 quiet" \
        -drive "file=$work/in.tar,format=raw,if=virtio" -drive "file=$work/out.tar,format=raw,if=virtio" < /dev/null > "$work/console" 2>&1 || true
    tar xf "$work/out.tar" -C "$1" 2>/dev/null || true
    [ -e "$1/out/dmesg" ] || { echo "the virtual machine did not finish:"; tail -50 "$work/console"; exit 1; }
}

encode=$work/encode; mkdir -p "$encode/raw"
picture() { ffmpeg -hide_banner -loglevel error -f lavfi -i "$2" -frames:v "$3" -pix_fmt nv12 -f rawvideo "$encode/raw/$1.nv12"; }
picture a testsrc2=s=640x360 20; picture b mandelbrot=s=960x540 12; picture c testsrc2=s=800x448 12
picture d testsrc2=s=642x362 8; picture e testsrc2=s=1920x1080 6
cat > "$encode/job.sh" <<'END'
insmod /modules/vicodec.ko; sleep 1
encode() { # name, raw picture, width, height, colours
    v4l2-ctl -d /dev/video0 --set-fmt-video-out=width=$3,height=$4,pixelformat=NV12$5 --set-fmt-video=pixelformat=H264 \
        --set-selection-output=target=crop,width=$3,height=$4 --stream-mmap --stream-out-mmap \
        --stream-from=raw/$2.nv12 --stream-to=out/$1.fwht
}
encode a a 640 360; encode b b 960 540; encode c c 800 448; encode d d 642 362; encode e e 1920 1080
encode a601 a 640 360 ,colorspace=smpte170m; encode a2020 a 640 360 ,colorspace=bt2020
encode a709f a 640 360 ,colorspace=rec709,quantization=full-range; encode ajpeg a 640 360 ,colorspace=jpeg
END
machine "$encode"

decode=$work/decode; mkdir "$decode"
python3 "$here/v4l2_cases.py" write "$encode/out" "$decode/scripts" "$damaged"
cat > "$decode/job.sh" <<'END'
both() { # driver, scripts
    mkdir out/$1
    for script in $2; do
        name=${script#scripts/}
        rust < $script > out/$1/$name.rust 2>&1; echo "> exit $?" >> out/$1/$name.rust
        blood decoders < $script > out/$1/$name.blood 2>&1; echo "> exit $?" >> out/$1/$name.blood
    done
}
for planes in 0 1; do
    insmod /modules/vicodec.ko multiplanar=$planes; sleep 1
    both vicodec-multiplanar$planes "scripts/*"
    rmmod vicodec
done
insmod /modules/visl.ko; sleep 1
both visl scripts/request-api
END
machine "$decode"
python3 "$here/v4l2_cases.py" compare "$decode/scripts" "$decode/out"
