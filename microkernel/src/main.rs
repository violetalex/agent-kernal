//! os crate：用 QEMU 启动 build.rs 生成的 BIOS 磁盘镜像。

use std::process::Command;

fn main() {
    let bios_path = env!("BIOS_PATH");

    let mut cmd = Command::new(r"C:\Program Files\qemu\qemu-system-x86_64.exe");
    cmd.arg("-drive").arg(format!("format=raw,file={bios_path}"));
    cmd.arg("-serial").arg("mon:stdio"); // 串口输出到终端
    cmd.arg("-display").arg("none"); // 不显示图形
    cmd.arg("-device")
        .arg("isa-debug-exit,iobase=0xf4,iosize=0x04");

    let mut child = cmd.spawn().expect("failed to start qemu-system-x86_64");
    let status = child.wait().expect("failed to wait on qemu");
    match status.code() {
        Some(0x21) => println!("[ok] kernel exited successfully (0x10 << 1 | 1)"),
        Some(code) => println!("[qemu exited with code {code}]"),
        None => println!("[qemu terminated by signal]"),
    }
}
