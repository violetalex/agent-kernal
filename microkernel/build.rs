use std::path::PathBuf;

fn main() {
    // cargo 设置：构建脚本输出目录
    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    // artifact 依赖设置：内核 ELF 路径（包名 kernel、bin 名 kernel）
    let kernel = PathBuf::from(std::env::var_os("CARGO_BIN_FILE_KERNEL_kernel").unwrap());

    // 创建 BIOS 可启动磁盘镜像
    let bios_path = out_dir.join("bios.img");
    bootloader::BiosBoot::new(&kernel)
        .create_disk_image(&bios_path)
        .unwrap();

    println!("cargo:rustc-env=BIOS_PATH={}", bios_path.display());
}
