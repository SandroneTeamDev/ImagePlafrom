package SandroneDevTeam.ImagePlafrom

import android.content.Context
import android.net.Uri
import java.io.File
import java.io.FileOutputStream

/**
 * 把 content:// URI 解析成 Rust Core 能访问的真实文件路径。
 *
 * Android 的 GetContent 返回的是 content:// URI（Scoped Storage），不是真实路径。
 * 必须把内容复制到应用的私有 cache 目录，再把 cache 里的真实路径传给 Core。
 */
object UriResolver {

    /** 把 URI 内容复制到 cache，返回真实文件路径；失败返回 null */
    fun resolveToCache(context: Context, uriString: String): String? {
        return try {
            val uri = Uri.parse(uriString)
            val displayName = queryDisplayName(context, uri) ?: "file"
            val safeName = displayName.replace(Regex("[^A-Za-z0-9._-]"), "_")
            val out = File(context.cacheDir, "import_${System.currentTimeMillis()}_$safeName")

            context.contentResolver.openInputStream(uri)?.use { input ->
                FileOutputStream(out).use { output ->
                    input.copyTo(output, 64 * 1024)
                }
            } ?: return null

            out.absolutePath
        } catch (e: Exception) {
            null
        }
    }

    /** 查询显示名 */
    private fun queryDisplayName(context: Context, uri: Uri): String? {
        val projection = arrayOf(android.provider.OpenableColumns.DISPLAY_NAME)
        return try {
            context.contentResolver.query(uri, projection, null, null, null)?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val idx = cursor.getColumnIndex(android.provider.OpenableColumns.DISPLAY_NAME)
                    if (idx >= 0) cursor.getString(idx) else null
                } else null
            }
        } catch (e: Exception) {
            null
        }
    }
}
