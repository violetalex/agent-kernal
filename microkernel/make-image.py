import os, struct
from pyfatfs.PyFat import PyFat
from pyfatfs.PyFatFS import PyFatFS

HERE = os.path.dirname(os.path.abspath(__file__))
LIMINE = os.path.join(HERE, "limine", "limine-binary")
KERNEL = os.path.join(HERE, "target", "x86_64-unknown-none", "debug", "microkernel")
IMAGE = os.path.join(HERE, "boot.img")
PART = os.path.join(HERE, "part.fat")

SECTOR = 512
TOTAL = 32 * 1024 * 1024
TOTAL_SECTORS = TOTAL // SECTOR
PART_START = 2048
PART_SECTORS = TOTAL_SECTORS - PART_START

# 1. 建整盘镜像
with open(IMAGE, "wb") as f:
    f.truncate(TOTAL)

# 2. 写 MBR + 分区表（FAT16 LBA，类型 0x0E）
mbr = bytearray(SECTOR)
mbr[446] = 0x80
mbr[450] = 0x0E
mbr[454:458] = struct.pack("<I", PART_START)
mbr[458:462] = struct.pack("<I", PART_SECTORS)
mbr[510:512] = b"\x55\xaa"
with open(IMAGE, "r+b") as f:
    f.seek(0)
    f.write(mbr)

# 3. 在分区文件上建 FAT16
with open(PART, "wb") as f:
    f.truncate(PART_SECTORS * SECTOR)
fat = PyFat()
fat.mkfs(PART, PyFat.FAT_TYPE_FAT16, size=PART_SECTORS * SECTOR)
fat.close()

# 4. 往分区写文件
fs = PyFatFS(PART)
with open(os.path.join(LIMINE, "limine-bios.sys"), "rb") as f:
    fs.writebytes("/limine-bios.sys", f.read())
fs.writebytes("/limine.conf", b"default_entry: 1\ntimeout: 0\nverbose: yes\n\n/Kernel\n    protocol: limine\n    path: boot(1):/kernel.elf\n")
with open(KERNEL, "rb") as f:
    fs.writebytes("/kernel.elf", f.read())
fs.close()

# 5. 把分区拼回整盘镜像
with open(IMAGE, "r+b") as out, open(PART, "rb") as inp:
    out.seek(PART_START * SECTOR)
    out.write(inp.read())

os.remove(PART)
print("IMAGE_OK", os.path.getsize(IMAGE))
