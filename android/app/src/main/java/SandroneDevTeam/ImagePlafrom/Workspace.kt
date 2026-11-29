package SandroneDevTeam.ImagePlafrom

import android.content.Context
import java.io.File

/**
 * 工作区管理器（参考 TIK 的项目隔离模型）
 *
 * 工作区根目录：/sdcard/ImagePlafrom/
 * 每个项目：/sdcard/ImagePlafrom/Project-<名称>/
 * 项目内文件自动分类检测：img / br / dat / payload / super
 */
object Workspace {

    const val ROOT_NAME = "ImagePlafrom"
    private const val PREFIX = "Project-"

    /** 获取工作区根目录 */
    fun root(context: Context): File {
        val sdcard = context.getExternalFilesDir(null)?.parentFile?.parentFile?.parentFile
            ?: File("/sdcard")
        // 优先用公共目录 /sdcard/ImagePlafrom
        val public = File("/sdcard/$ROOT_NAME")
        return if (public.exists() || canWrite(public)) public else File(sdcard, ROOT_NAME)
    }

    private fun canWrite(f: File): Boolean = try {
        f.mkdirs()
        val probe = File(f, ".probe")
        probe.createNewFile()
        probe.delete()
        true
    } catch (e: Exception) { false }

    /** 确保所有项目文件夹的父目录存在 */
    fun ensureRoot(context: Context): File {
        val r = root(context)
        r.mkdirs()
        return r
    }

    /** 列出所有项目（Project-* 文件夹） */
    fun listProjects(context: Context): List<Project> {
        val r = ensureRoot(context)
        return r.listFiles()
            ?.filter { it.isDirectory && it.name.startsWith(PREFIX) }
            ?.map { Project(it.name.removePrefix(PREFIX), it) }
            ?.sortedBy { it.name }
            ?: emptyList()
    }

    /** 创建项目 */
    fun createProject(context: Context, name: String): Project? {
        if (name.isBlank()) return null
        val safe = name.replace(Regex("[^A-Za-z0-9_\\-一-龥]"), "_")
        var dir = File(ensureRoot(context), "$PREFIX$safe")
        if (dir.exists()) {
            val suffix = System.currentTimeMillis() % 100000
            dir = File(ensureRoot(context), "${PREFIX}${safe}_$suffix")
        }
        dir.mkdirs()
        File(dir, "output").mkdirs()
        return Project(dir.name.removePrefix(PREFIX), dir)
    }

    /** 删除项目 */
    fun deleteProject(project: Project): Boolean {
        fun deleteRecursively(f: File): Boolean {
            if (f.isDirectory) f.listFiles()?.forEach { deleteRecursively(it) }
            return f.delete()
        }
        return deleteRecursively(project.dir)
    }

    /** 检测项目中的文件并分类 */
    fun scanFiles(project: Project): ProjectFiles {
        val files = project.dir.listFiles()?.filter { it.isFile } ?: emptyList()
        return ProjectFiles(
            images = files.filter { it.name.endsWith(".img", true) },
            brs = files.filter { it.name.endsWith(".br", true) },
            dats = files.filter { it.name.endsWith(".dat", true) && !it.name.endsWith(".transfer.list", true) },
            lists = files.filter { it.name.endsWith(".transfer.list", true) },
            payloads = files.filter { it.name.endsWith("payload.bin", true) },
            supers = files.filter { it.name.endsWith("super.img", true) },
            binaries = files.filter { it.name.endsWith(".bin", true) && !it.name.contains("payload", true) },
            others = files.filter { f ->
                !f.name.endsWith(".img", true) && !f.name.endsWith(".br", true) &&
                !f.name.endsWith(".dat", true) && !f.name.endsWith(".transfer.list", true) &&
                !f.name.endsWith(".bin", true)
            },
            all = files
        )
    }

    /** 导入文件到项目（从 content:// URI） */
    fun importFile(context: Context, project: Project, uri: String): String? {
        val realPath = UriResolver.resolveToCache(context, uri) ?: return null
        val src = File(realPath)
        if (!src.exists()) return null
        val dest = File(project.dir, src.name)
        // 避免覆盖
        val finalDest = if (dest.exists()) {
            File(project.dir, "${System.currentTimeMillis()}_${src.name}")
        } else dest
        src.copyTo(finalDest, overwrite = true)
        return finalDest.name
    }

    /** 为 br/dat 查找对应的 transfer.list */
    fun findTransferList(project: Project, targetName: String): File? {
        val files = scanFiles(project)
        val base = when {
            targetName.endsWith(".new.dat.br", true) -> targetName.removeSuffix(".new.dat.br")
            targetName.endsWith(".dat.br", true) -> targetName.removeSuffix(".dat.br")
            targetName.endsWith(".br", true) -> targetName.removeSuffix(".br")
            targetName.endsWith(".new.dat", true) -> targetName.removeSuffix(".new.dat")
            targetName.endsWith(".dat", true) -> targetName.removeSuffix(".dat")
            else -> targetName.substringBeforeLast(".")
        }
        return files.lists.find { it.name.equals("$base.transfer.list", true) }
            ?: files.lists.firstOrNull()  // 回退：项目里只有一个 transfer.list
    }
}

data class Project(val name: String, val dir: File) {
    /** 项目总大小（字节） */
    fun sizeBytes(): Long {
        fun size(f: File): Long = if (f.isDirectory) (f.listFiles()?.sumOf { size(it) } ?: 0L) else f.length()
        return size(dir)
    }
    /** 最后修改时间（毫秒） */
    fun lastModified(): Long = dir.lastModified()
}

/** 格式化字节大小 */
fun formatSize(bytes: Long): String = when {
    bytes >= 1024L * 1024 * 1024 -> String.format("%.1f GB", bytes / 1024.0 / 1024 / 1024)
    bytes >= 1024L * 1024 -> String.format("%.1f MB", bytes / 1024.0 / 1024)
    bytes >= 1024 -> String.format("%.1f KB", bytes / 1024.0)
    else -> "$bytes B"
}

data class ProjectFiles(
    val images: List<File>,
    val brs: List<File>,
    val dats: List<File>,
    val lists: List<File>,
    val payloads: List<File>,
    val supers: List<File>,
    val binaries: List<File>,
    val others: List<File>,
    val all: List<File>
) {
    fun isEmpty() = all.isEmpty()
    fun summary() = buildString {
        append("文件统计：").append(all.size).append(" 个\n")
        if (images.isNotEmpty()) append("  IMG: ${images.size}\n")
        if (brs.isNotEmpty()) append("  BR: ${brs.size}\n")
        if (dats.isNotEmpty()) append("  DAT: ${dats.size}\n")
        if (lists.isNotEmpty()) append("  transfer.list: ${lists.size}\n")
        if (payloads.isNotEmpty()) append("  payload: ${payloads.size}\n")
        if (supers.isNotEmpty()) append("  super: ${supers.size}\n")
        if (binaries.isNotEmpty()) append("  BIN: ${binaries.size}\n")
        if (others.isNotEmpty()) append("  其他: ${others.size}\n")
    }
}
