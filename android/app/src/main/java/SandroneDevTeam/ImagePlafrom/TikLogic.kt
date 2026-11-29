package SandroneDevTeam.ImagePlafrom

import android.content.Context
import java.io.File

/**
 * TIK 风格的项目处理逻辑
 *
 * 解包：扫描项目文件 → 自动识别类型 → 按 TIK 规则解包到同名目录
 * 打包：扫描项目目录 → 按配置的文件系统/格式打包
 */
object TikLogic {

    /** 识别文件类型（对应 TIK 的 gettype） */
    enum class FileKind { BR, DAT, IMG_SPARSE, IMG_FS, PAYLOAD, SUPER, UNKNOWN }

    data class DetectedFile(val file: File, val kind: FileKind, val typeLabel: String)

    /** 扫描并识别项目里的文件（解包视角） */
    fun detectUnpackFiles(project: Project, context: Context): List<DetectedFile> {
        val files = project.dir.listFiles()?.filter { it.isFile } ?: return emptyList()
        return files.mapNotNull { f ->
            when {
                f.name.endsWith(".br", true) -> DetectedFile(f, FileKind.BR, "BR")
                f.name.endsWith(".new.dat", true) || f.name.endsWith(".dat", true) -> DetectedFile(f, FileKind.DAT, "DAT")
                f.name.equals("payload.bin", true) -> DetectedFile(f, FileKind.PAYLOAD, "BIN")
                f.name.equals("super.img", true) -> DetectedFile(f, FileKind.SUPER, "SUPER")
                f.name.endsWith(".img", true) -> {
                    when (Core.detectFormatLogged(f.absolutePath)) {
                        "android-sparse" -> DetectedFile(f, FileKind.IMG_SPARSE, "SPARSE")
                        "ext4-image" -> DetectedFile(f, FileKind.IMG_FS, "EXT4")
                        "erofs-image" -> DetectedFile(f, FileKind.IMG_FS, "EROFS")
                        "f2fs-image" -> DetectedFile(f, FileKind.IMG_FS, "F2FS")
                        else -> DetectedFile(f, FileKind.IMG_SPARSE, "IMG")
                    }
                }
                else -> null
            }
        }.sortedBy { it.kind.ordinal }
    }

    /** 获取 br/dat 对应的 transfer.list */
    fun transferList(project: Project, name: String): File? {
        val base = name.removeSuffix(".br").removeSuffix(".new.dat").removeSuffix(".dat")
        val list = File(project.dir, "$base.transfer.list")
        return if (list.exists()) list else project.dir.listFiles()?.find { it.name.endsWith(".transfer.list", true) }
    }

    /** 解包到同名目录（TIK 规则） */
    fun unpack(project: Project, item: DetectedFile): String {
        val outDir = File(project.dir, targetDirName(item.file.name))
        outDir.mkdirs()
        return when (item.kind) {
            FileKind.BR -> {
                val list = transferList(project, item.file.name)
                    ?: return "❌ ${item.file.name}: 缺少 transfer.list"
                val sz = Core.unpackDatBrLogged(item.file.absolutePath, list.absolutePath, File(outDir, "${baseName(item.file.name)}.img").absolutePath)
                if (sz >= 0) "✅ ${item.file.name} → ${outDir.name}/ ($sz)" else "❌ ${item.file.name} 解包失败"
            }
            FileKind.DAT -> {
                val list = transferList(project, item.file.name)
                    ?: return "❌ ${item.file.name}: 缺少 transfer.list"
                val sz = Core.sdat2imgLogged(list.absolutePath, item.file.absolutePath, File(outDir, "${baseName(item.file.name)}.img").absolutePath)
                if (sz >= 0) "✅ ${item.file.name} → ${outDir.name}/ ($sz)" else "❌ DAT 解包失败"
            }
            FileKind.IMG_SPARSE -> {
                val sz = Core.unsparseLogged(item.file.absolutePath, File(outDir, "${baseName(item.file.name)}_raw.img").absolutePath)
                if (sz >= 0) "✅ ${item.file.name}(sparse) → ${outDir.name}/ ($sz)" else "❌ 解包失败"
            }
            FileKind.IMG_FS -> {
                val fmt = Core.detectFormatLogged(item.file.absolutePath)
                val n = when (fmt) {
                    "ext4-image" -> Core.extractExt4Logged(item.file.absolutePath, outDir.absolutePath)
                    "erofs-image" -> Core.extractErofsLogged(item.file.absolutePath, outDir.absolutePath)
                    "f2fs-image" -> Core.extractF2fsLogged(item.file.absolutePath, outDir.absolutePath)
                    else -> -1
                }
                if (n >= 0) {
                    // TIK: 记录目录→fs 类型 + 原大小，供打包页识别
                    val fsIdx = when (fmt) { "ext4-image" -> 0; "erofs-image" -> 1; "f2fs-image" -> 2; else -> 0 }
                    writeFsConfig(File(project.dir, "config"), outDir.name, fsIdx)
                    saveOriginalSize(project, outDir.name, (item.file.length() / 1024 / 1024).toLong())
                    "✅ ${item.file.name}($fmt) → ${outDir.name}/ ($n 文件)"
                } else "❌ 解包失败"
            }
            FileKind.PAYLOAD -> {
                val parts = Core.listPartitionsLogged(item.file.absolutePath)
                if (parts.startsWith("ERROR")) "❌ $parts" else "✅ payload 分区: ${parts.lines().take(3).joinToString(", ")}..."
            }
            FileKind.SUPER -> {
                val parts = Core.listSuperPartitionsLogged(item.file.absolutePath)
                if (parts.startsWith("ERROR")) "❌ $parts" else "✅ 动态分区: ${parts.lines().take(3).joinToString(", ")}..."
            }
            FileKind.UNKNOWN -> "❓ 未知类型"
        }
    }

    /** 输出目录名（TIK 规则：去掉 .new.dat.br 等后缀） */
    private fun targetDirName(name: String): String {
        return when {
            name.endsWith(".new.dat.br", true) -> name.removeSuffix(".new.dat.br")
            name.endsWith(".dat.br", true) -> name.removeSuffix(".dat.br")
            name.endsWith(".br", true) -> name.removeSuffix(".br")
            name.endsWith(".new.dat", true) -> name.removeSuffix(".new.dat")
            name.endsWith(".dat", true) -> name.removeSuffix(".dat")
            name.endsWith(".img", true) -> name.removeSuffix(".img")
            name.endsWith(".bin", true) -> name.removeSuffix(".bin")
            else -> name.substringBeforeLast(".")
        }
    }

    private fun baseName(name: String) = targetDirName(name)

    /** 扫描可打包的目录（TIK 规则：有内容目录即可打包，用 config 记录 fs 类型） */
    fun detectPackDirs(project: Project): List<PackDir> {
        val configDir = File(project.dir, "config")
        configDir.mkdirs()
        return project.dir.listFiles()
            ?.filter { it.isDirectory && it.name != "config" && it.name != "output" }
            ?.filter { dir -> File(configDir, "${dir.name}_fs_config").exists() } // TIK: 只列有元数据的分区目录
            ?.map { dir ->
                val fs = readFsConfig(configDir, dir.name)
                PackDir(dir, fs)
            }
            ?.sortedBy { it.dir.name }
            ?: emptyList()
    }

    data class PackDir(val dir: File, val fsType: Int) // 0=ext4,1=erofs,2=f2fs

    /** 项目里所有目录（含未识别的），供 UI 提示哪些被忽略 */
    fun allDirs(project: Project): List<File> = project.dir.listFiles()
        ?.filter { it.isDirectory && it.name !in listOf("config", "output") }
        ?: emptyList()

    private fun readFsConfig(configDir: File, name: String): Int {
        val f = File(configDir, "${name}_fs_config")
        return if (f.exists()) f.readText().trim().toIntOrNull() ?: 0 else 0
    }

    private fun writeFsConfig(configDir: File, name: String, fsType: Int) {
        File(configDir, "${name}_fs_config").writeText(fsType.toString())
    }

    /** 读取原大小（TIK: config/<name>_size.txt） */
    fun readOriginalSize(project: Project, name: String): Long {
        val f = File(File(project.dir, "config"), "${name}_size.txt")
        return if (f.exists()) f.readText().trim().toLongOrNull() ?: 0L else 0L
    }

    /** 保存原大小 */
    fun saveOriginalSize(project: Project, name: String, sizeMb: Long) {
        val cfg = File(project.dir, "config"); cfg.mkdirs()
        File(cfg, "${name}_size.txt").writeText(sizeMb.toString())
    }

    /** 目录实际大小（MB） */
    fun dirSizeMb(dir: File): Long {
        fun size(f: File): Long = if (f.isDirectory) (f.listFiles()?.sumOf { size(it) } ?: 0L) else f.length()
        return size(dir) / 1024 / 1024
    }

    /** 计算打包大小（TIK 逻辑：优先原大小，太小则动态计算，block 对齐） */
    fun calcSizeMb(project: Project, packDir: PackDir, mode: Int, customMb: Long, blockSize: Int, fs: Int = 0): Long {
        val actualMb = dirSizeMb(packDir.dir)
        val originalMb = readOriginalSize(project, packDir.dir.name)
        // ext4/f2fs 格式化需要 ~20% 元数据开销（inode/journal），erofs 几乎无开销
        val overhead = if (fs == 1) 1.05 else 1.30
        val needed = (actualMb * overhead).toLong() + 16
        val baseMb = when (mode) {
            0 -> maxOf(originalMb, needed)                    // 自动：原大小或实际需求(含开销)
            1 -> maxOf(originalMb, needed)                    // 原大小：也不能小于实际需求
            2 -> maxOf(customMb, needed)                      // 指定：用户值太小则强制抬到实际需求
            else -> needed
        }
        // 向上对齐到块（TIK: size = img_size0 / BLOCKSIZE）
        val aligned = ((baseMb * 1024 * 1024) / blockSize) * blockSize
        return maxOf(aligned / 1024 / 1024 + 1, needed)
    }

    /** 打包单个目录（TIK inpacker 逻辑）
     * fsOverride: -1=跟随目录标签, 0=ext4, 1=erofs, 2=f2fs
     */
    fun pack(project: Project, packDir: PackDir, outFormat: Int, blockSize: Int, sizeMb: Long, context: Context, brQuality: Int, fsOverride: Int = -1, erofsAlgo: String = "lz4hc", erofsLevel: Int = 8): String {
        val fs = if (fsOverride >= 0) fsOverride else packDir.fsType
        writeFsConfig(File(project.dir, "config"), packDir.dir.name, fs)
        val outDir = File(project.dir, "output"); outDir.mkdirs()
        val name = packDir.dir.name
        var imgFile = File(outDir, "${name}.img")

        val fsNames = arrayOf("ext4", "erofs", "f2fs")
        // erofs 用压缩 API（lz4hc），其他用通用 buildFsImage
        val built = if (fs == 1) {
            Core.buildErofsCompressedLogged(packDir.dir.absolutePath, imgFile.absolutePath, blockSize, erofsAlgo, erofsLevel)
        } else {
            Core.buildFsImageLogged(packDir.dir.absolutePath, imgFile.absolutePath, fs + 2, blockSize, sizeMb)
        }
        if (built < 0) return "❌ $name 文件系统构建失败 ($built)"

        // TIK: dat/br 前先 img2simg (sparse)
        if (outFormat == 1 || outFormat == 2) {
            val sparseFile = File(outDir, "${name}_sparse.img")
            val sp = Core.packImgToSparseLogged(imgFile.absolutePath, sparseFile.absolutePath, blockSize)
            if (sp >= 0) { imgFile.delete(); imgFile = sparseFile }
        }

        return when (outFormat) { // 0=img, 1=dat, 2=br
            0 -> "✅ ${name}.img (${fsNames.getOrNull(fs)}) $built 字节, block=$blockSize"
            1 -> {
                val tr = File(outDir, "${name}.transfer.list")
                val dat = File(outDir, "${name}.new.dat")
                val sz = Core.packImgToDatLogged(imgFile.absolutePath, tr.absolutePath, dat.absolutePath)
                if (sz >= 0) "✅ ${name}.new.dat ($sz 块, block=$blockSize)" else "❌ DAT 失败"
            }
            2 -> {
                val tr = File(outDir, "${name}.transfer.list")
                val dat = File(outDir, "${name}.new.dat")
                val br = File(outDir, "${name}.new.dat.br")
                Core.packImgToDatLogged(imgFile.absolutePath, tr.absolutePath, dat.absolutePath)
                val sz = Core.compressBrLogged(dat.absolutePath, br.absolutePath, brQuality)
                if (sz >= 0) "✅ ${name}.new.dat.br ($sz 字节, br=$brQuality)" else "❌ BR 失败"
            }
            else -> "❓ 未知格式"
        }
    }
}
