package SandroneDevTeam.ImagePlafrom

import android.util.Log
import java.io.File

/**
 * ImagePlafrom Rust Core 的 Kotlin 绑定
 *
 * 通过 JNI 调用纯 Rust 核心层。所有调用都会记录到 [callLog]，方便调试。
 */
object Core {

    private const val TAG = "ImagePlafromCore"

    /** 调用日志（最新在前），UI 可显示并复制 */
    val callLog = mutableListOf<String>()
    private const val MAX_LOG = 100

    /** 崩溃日志持久化文件（Application 启动时传入） */
    private var crashFile: File? = null

    /** 初始化日志持久化（在 MainActivity 启动时调用） */
    fun initLogFile(filesDir: File, cacheDir: File) {
        crashFile = File(filesDir, "crash.log")
        // 读取上次崩溃日志
        crashFile?.takeIf { it.exists() }?.readText()?.lines()?.filter { it.isNotBlank() }?.let { lines ->
            synchronized(callLog) {
                callLog.addAll(0, lines.map { "📌上次崩溃: $it" })
            }
        }
    }

    init {
        // 捕获全局崩溃，写入文件供下次启动读取（真机无法 adb 时定位闪退）
        val prevHandler = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, e ->
            val sw = java.io.StringWriter()
            e.printStackTrace(java.io.PrintWriter(sw))
            log("CRASH", "${thread.name}: ${sw.toString().take(3000)}")
            throw e // 保持系统默认崩溃行为
        }
        try {
            System.loadLibrary("imageplafrom_jni")
            log("INFO", "Core 库加载成功")
        } catch (e: Throwable) {
            log("ERROR", "Core 库加载失败: ${e.message}")
        }
    }

    private fun log(level: String, msg: String) {
        val line = "[${System.currentTimeMillis() % 100000}] $level: $msg"
        synchronized(callLog) {
            callLog.add(0, line)
            if (callLog.size > MAX_LOG) callLog.removeAt(callLog.lastIndex)
        }
        when (level) {
            "ERROR" -> Log.e(TAG, msg)
            "CRASH" -> {
                Log.e(TAG, msg)
                try {
                    crashFile?.appendText("$line\n")
                } catch (_: Exception) {}
            }
            "WARN" -> Log.w(TAG, msg)
            else -> Log.d(TAG, msg)
        }
    }

    /** 包装 JNI 调用：记录参数、结果、耗时、异常 */
    private inline fun <T> call(name: String, vararg args: Any?, block: () -> T): T {
        val argStr = args.joinToString(", ") { "\"$it\"" }
        log("CALL", "$name($argStr)")
        val t = System.currentTimeMillis()
        return try {
            val r = block()
            val ms = System.currentTimeMillis() - t
            val rStr = when (r) {
                is String -> if (r.length > 200) r.take(200) + "..." else r
                else -> r.toString()
            }
            log("OK", "$name -> $rStr (${ms}ms)")
            r
        } catch (e: Throwable) {
            val ms = System.currentTimeMillis() - t
            log("ERROR", "$name 抛异常: ${e.javaClass.simpleName}: ${e.message} (${ms}ms)")
            throw e
        }
    }

    // ===== 版本/能力 =====
    external fun coreVersion(): String
    external fun banner(): String
    external fun supportedFormats(): String

    // ===== 格式探测 =====
    external fun detectFormat(path: String): String
    external fun detectFormatBytes(bytes: ByteArray): String

    // ===== gzip/DSU =====
    external fun gzipOriginalSize(path: String): Long
    external fun checkAlignment(size: Long): Boolean

    // ===== sparse =====
    external fun isSparse(path: String): Boolean
    external fun unsparse(input: String, output: String): Long
    external fun sparsePack(input: String, output: String, blockSize: Int): Long

    // ===== OTA payload =====
    external fun listPartitions(payload: String): String
    external fun extractPartition(payload: String, partition: String, output: String): Int
    external fun extractPartitionDiff(payload: String, partition: String, oldImage: String, output: String): Int

    // ===== super.img =====
    external fun listSuperPartitions(superImg: String): String
    external fun unpackSuper(superImg: String, outputDir: String): Int

    // ===== dat/br =====
    external fun unpackDatBr(brPath: String, transferPath: String, output: String): Long
    external fun sdat2img(transfer: String, data: String, output: String): Long
    external fun decompressBr(br: String, output: String): Long
    external fun packImgToBr(img: String, transfer: String, data: String, br: String, quality: Int): Long

    // ===== 打包 =====
    external fun autoSize(srcDir: String): Long
    external fun buildFsImage(srcDir: String, output: String, fsType: Int, blockSize: Int, sizeMb: Long): Long
    external fun buildErofsCompressed(srcDir: String, output: String, blockSize: Int, algo: String, level: Int): Long
    external fun packImgToDat(img: String, transfer: String, dat: String): Long
    external fun compressBr(dat: String, br: String, quality: Int): Long
    external fun packImgToSparse(img: String, sparse: String, blockSize: Int): Long

    // ===== 文件系统解包 =====
    external fun extractExt4(image: String, outputDir: String): Int
    external fun extractErofs(image: String, outputDir: String): Int
    external fun extractF2fs(image: String, outputDir: String): Int

    // ===== 带日志的包装方法（UI 调用这些）=====

    fun coreVersionLogged(): String = call("coreVersion") { coreVersion() }
    fun supportedFormatsLogged(): String = call("supportedFormats") { supportedFormats() }
    fun detectFormatLogged(path: String): String = call("detectFormat", path) { detectFormat(path) }
    fun gzipOriginalSizeLogged(path: String): Long = call("gzipOriginalSize", path) { gzipOriginalSize(path) }
    fun isSparseLogged(path: String): Boolean = call("isSparse", path) { isSparse(path) }
    fun unsparseLogged(input: String, output: String): Long = call("unsparse", input, output) { unsparse(input, output) }
    fun listPartitionsLogged(payload: String): String = call("listPartitions", payload) { listPartitions(payload) }
    fun listSuperPartitionsLogged(superImg: String): String = call("listSuperPartitions", superImg) { listSuperPartitions(superImg) }
    fun unpackDatBrLogged(brPath: String, transferPath: String, output: String): Long = call("unpackDatBr", brPath, transferPath, output) { unpackDatBr(brPath, transferPath, output) }
    fun sdat2imgLogged(transfer: String, data: String, output: String): Long = call("sdat2img", transfer, data, output) { sdat2img(transfer, data, output) }
    fun decompressBrLogged(br: String, output: String): Long = call("decompressBr", br, output) { decompressBr(br, output) }
    fun packImgToBrLogged(img: String, transfer: String, data: String, br: String, quality: Int): Long = call("packImgToBr", img, transfer, data, br, quality) { packImgToBr(img, transfer, data, br, quality) }
    fun autoSizeLogged(srcDir: String): Long = call("autoSize", srcDir) { autoSize(srcDir) }
    fun buildFsImageLogged(srcDir: String, output: String, fsType: Int, blockSize: Int, sizeMb: Long): Long = call("buildFsImage", srcDir, output, fsType, blockSize, sizeMb) { buildFsImage(srcDir, output, fsType, blockSize, sizeMb) }
    fun buildErofsCompressedLogged(srcDir: String, output: String, blockSize: Int, algo: String, level: Int): Long = call("buildErofsCompressed", srcDir, output, blockSize, algo, level) { buildErofsCompressed(srcDir, output, blockSize, algo, level) }
    fun packImgToDatLogged(img: String, transfer: String, dat: String): Long = call("packImgToDat", img, transfer, dat) { packImgToDat(img, transfer, dat) }
    fun compressBrLogged(dat: String, br: String, quality: Int): Long = call("compressBr", dat, br, quality) { compressBr(dat, br, quality) }
    fun packImgToSparseLogged(img: String, sparse: String, blockSize: Int): Long = call("packImgToSparse", img, sparse, blockSize) { packImgToSparse(img, sparse, blockSize) }

    fun extractPartitionLogged(payload: String, part: String, out: String): Int = call("extractPartition", payload, part, out) { extractPartition(payload, part, out) }
    fun extractPartitionDiffLogged(payload: String, part: String, old: String, out: String): Int = call("extractPartitionDiff", payload, part, old, out) { extractPartitionDiff(payload, part, old, out) }
    fun extractExt4Logged(image: String, out: String): Int = call("extractExt4", image, out) { extractExt4(image, out) }
    fun extractErofsLogged(image: String, out: String): Int = call("extractErofs", image, out) { extractErofs(image, out) }
    fun extractF2fsLogged(image: String, out: String): Int = call("extractF2fs", image, out) { extractF2fs(image, out) }

    /** Core 是否可用 */
    fun isAvailable(): Boolean = try {
        coreVersion().isNotBlank()
    } catch (e: Throwable) {
        false
    }

    /** 导出日志文本（供用户复制） */
    fun dumpLog(): String = synchronized(callLog) {
        callLog.joinToString("\n")
    }
}
