package SandroneDevTeam.ImagePlafrom

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import kotlinx.coroutines.delay
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.content.ContextCompat
import java.io.File

class MainActivity : ComponentActivity() {
    private var filePickerCallback: ((String) -> Unit)? = null
    private val pickFile = registerForActivityResult(ActivityResultContracts.GetContent()) { uri ->
        uri?.let { filePickerCallback?.invoke(it.toString()) }
    }
    fun pickFile(onResult: (String) -> Unit) { filePickerCallback = onResult; pickFile.launch("*/*") }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        Core.initLogFile(filesDir, cacheDir)
        requestStoragePermission()
        setContent {
            ImagePlafromTheme {
                Surface(modifier = Modifier.fillMaxSize(), color = Color.Black) {
                    MainScreen(onPickFile = { cb -> pickFile(cb) })
                }
            }
        }
    }

    private fun requestStoragePermission() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            if (!android.os.Environment.isExternalStorageManager()) {
                try { startActivity(android.content.Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION).setData(android.net.Uri.parse("package:$packageName"))) }
                catch (e: Exception) { startActivity(android.content.Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION)) }
            }
        } else if (ContextCompat.checkSelfPermission(this, Manifest.permission.WRITE_EXTERNAL_STORAGE) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(arrayOf(Manifest.permission.WRITE_EXTERNAL_STORAGE), 100)
        }
    }
}

@Composable
fun ImagePlafromTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = darkColorScheme(
            primary = Color(0xFF0A84FF), primaryContainer = Color(0xFF1C3A5E),
            secondary = Color(0xFF30D158), background = Color.Black, surface = Color(0xFF1C1C1E),
            onBackground = Color.White, onSurface = Color.White,
        ),
        typography = Typography(),
        shapes = Shapes(RoundedCornerShape(8.dp), RoundedCornerShape(12.dp), RoundedCornerShape(20.dp)),
        content = content
    )
}

// ============ 主框架 ============

@Composable
fun MainScreen(onPickFile: ((String) -> Unit) -> Unit) {
    var tab by remember { mutableIntStateOf(0) }
    var currentProject by remember { mutableStateOf<Project?>(null) }
    var refresh by remember { mutableIntStateOf(0) }
    Scaffold(
        containerColor = Color.Black,
        bottomBar = {
            NavigationBar(containerColor = Color(0xFF0A0A0A), tonalElevation = 0.dp) {
                NavigationBarItem(selected = tab == 0, onClick = { tab = 0; currentProject = null },
                    icon = { Icon(Icons.Default.Home, null) }, label = { Text("工作区") },
                    colors = NavigationBarItemDefaults.colors(selectedIconColor = Color(0xFF0A84FF), indicatorColor = Color(0xFF1C3A5E)))
                NavigationBarItem(selected = tab == 1, onClick = { tab = 1 },
                    icon = { Icon(Icons.Default.Info, null) }, label = { Text("关于") },
                    colors = NavigationBarItemDefaults.colors(selectedIconColor = Color(0xFF0A84FF), indicatorColor = Color(0xFF1C3A5E)))
            }
        }
    ) { padding ->
        Box(Modifier.padding(padding).fillMaxSize()) {
            when (tab) {
                0 -> if (currentProject == null) {
                    WorkspaceHomeScreen({ currentProject = it }, refresh, { refresh++ }, onPickFile)
                } else {
                    ProjectMenuScreen(currentProject!!, { currentProject = null }, onPickFile, refresh, { refresh++ })
                }
                1 -> AboutScreen()
            }
        }
    }
}

// ============ 工作区首页（镜像工坊风格）============

@Composable
fun WorkspaceHomeScreen(onOpenProject: (Project) -> Unit, refresh: Int, onRefresh: () -> Unit, onPickFile: ((String) -> Unit) -> Unit) {
    val context = LocalContext.current
    var showCreate by remember { mutableStateOf(false) }
    var newName by remember { mutableStateOf("") }
    var deleteTarget by remember { mutableStateOf<Project?>(null) }
    var core by remember { mutableStateOf("检测中") }
    // 搜索 / 排序 / 多选批量删除
    var search by remember { mutableStateOf("") }
    var sortMode by remember { mutableIntStateOf(0) } // 0=名称 1=时间 2=大小
    var selectionMode by remember { mutableStateOf(false) }
    val selected = remember { mutableStateListOf<Project>() }
    var batchDeleteConfirm by remember { mutableStateOf(false) }

    LaunchedEffect(Unit) { try { core = Core.coreVersionLogged() } catch (_: Throwable) { core = "失败" } }
    val allProjects = remember(refresh) { Workspace.listProjects(context) }
    // 过滤 + 排序
    val projects = remember(allProjects, search, sortMode) {
        val filtered = if (search.isBlank()) allProjects else allProjects.filter { it.name.contains(search, true) }
        when (sortMode) {
            0 -> filtered.sortedBy { it.name.lowercase() }
            1 -> filtered.sortedByDescending { it.lastModified() }
            2 -> filtered.sortedByDescending { it.sizeBytes() }
            else -> filtered
        }
    }

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 20.dp, vertical = 32.dp)) {
        // 标题栏：普通模式显示标题，多选模式显示操作
        Row(verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text("ImagePlafrom", style = MaterialTheme.typography.displaySmall.copy(fontWeight = FontWeight.Bold, color = Color.White))
                Text("Universal Android Firmware Tool · Alpha-α", style = MaterialTheme.typography.bodyMedium.copy(color = Color(0xFF888888)))
            }
            if (selectionMode) {
                TextButton(onClick = { selectionMode = false; selected.clear() }) { Text("取消", color = Color(0xFF0A84FF)) }
            }
        }
        Spacer(Modifier.height(8.dp))
        Text("🟢 Core $core", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF30D158)))
        Spacer(Modifier.height(24.dp))

        // 新建项目卡片（多选模式隐藏）
        if (!selectionMode) {
            Card(modifier = Modifier.width(180.dp).height(180.dp).clickable { showCreate = true },
                colors = CardDefaults.cardColors(containerColor = Color(0xFF1C1C1E)), shape = RoundedCornerShape(20.dp)) {
                Column(Modifier.fillMaxSize(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
                    Box(Modifier.size(56.dp).background(Color(0xFF0A84FF).copy(alpha=0.15f), CircleShape), Alignment.Center) {
                        Icon(Icons.Default.Add, null, tint = Color(0xFF0A84FF), modifier = Modifier.size(32.dp))
                    }
                    Spacer(Modifier.height(16.dp))
                    Text("新建项目", color = Color(0xFF0A84FF), fontWeight = FontWeight.Medium)
                }
            }
            Spacer(Modifier.height(24.dp))
        }

        // 空状态优化
        if (allProjects.isEmpty()) {
            Card(modifier = Modifier.fillMaxWidth(), colors = CardDefaults.cardColors(containerColor = Color(0xFF1C1C1E)), shape = RoundedCornerShape(16.dp)) {
                Column(Modifier.fillMaxWidth().padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
                    Icon(Icons.Default.Folder, null, tint = Color(0xFF666666), modifier = Modifier.size(48.dp))
                    Spacer(Modifier.height(12.dp))
                    Text("还没有项目", style = MaterialTheme.typography.titleMedium.copy(color = Color.White))
                    Spacer(Modifier.height(6.dp))
                    Text("点击上方「新建项目」创建，或直接把文件放入\n/sdcard/ImagePlafrom/Project-<名称>/ 目录", 
                        style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF888888)))
                }
            }
        } else {
            // 搜索框
            OutlinedTextField(value = search, onValueChange = { search = it },
                label = { Text("搜索项目") }, singleLine = true,
                leadingIcon = { Icon(Icons.Default.Menu, null) },
                modifier = Modifier.fillMaxWidth())
            Spacer(Modifier.height(8.dp))
            // 排序 + 多选切换
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("排序:", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF888888)))
                Spacer(Modifier.width(4.dp))
                listOf("名称", "时间", "大小").forEachIndexed { i, n ->
                    FilterChip(selected = sortMode == i, onClick = { sortMode = i }, label = { Text(n, fontSize = 11.sp) })
                    Spacer(Modifier.width(4.dp))
                }
                Spacer(Modifier.weight(1f))
                IconButton(onClick = { selectionMode = !selectionMode; selected.clear() }) {
                    Icon(if (selectionMode) Icons.Default.Check else Icons.Default.List, null, tint = Color(0xFF0A84FF))
                }
            }
            Spacer(Modifier.height(8.dp))
            Text("项目 (${projects.size})", style = MaterialTheme.typography.titleMedium.copy(color = Color(0xFF888888)))
            Spacer(Modifier.height(8.dp))

            // 批量操作条
            if (selectionMode && selected.isNotEmpty()) {
                Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp)) {
                    Text("已选 ${selected.size} 个", color = Color(0xFF0A84FF))
                    Spacer(Modifier.weight(1f))
                    Button(onClick = { batchDeleteConfirm = true }, colors = ButtonDefaults.buttonColors(containerColor = Color(0xFFFF453A))) {
                        Text("删除选中")
                    }
                }
                Spacer(Modifier.height(8.dp))
            }

            // 项目列表
            projects.forEach { p ->
                val isSel = selected.contains(p)
                Card(modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp).clickable {
                    if (selectionMode) { if (isSel) selected.remove(p) else selected.add(p) }
                    else onOpenProject(p)
                }, colors = CardDefaults.cardColors(containerColor = if (isSel) Color(0xFF1C3A5E) else Color(0xFF1C1C1E)), shape = RoundedCornerShape(16.dp)) {
                    Row(Modifier.padding(16.dp), verticalAlignment = Alignment.CenterVertically) {
                        if (selectionMode) {
                            Checkbox(checked = isSel, onCheckedChange = { if (it) selected.add(p) else selected.remove(p) })
                            Spacer(Modifier.width(8.dp))
                        }
                        Box(Modifier.size(48.dp).background(Color(0xFF0A84FF).copy(alpha=0.15f), CircleShape), Alignment.Center) { Icon(Icons.Default.Folder, null, tint = Color(0xFF0A84FF)) }
                        Spacer(Modifier.width(16.dp))
                        Column(Modifier.weight(1f)) {
                            Text(p.name, style = MaterialTheme.typography.titleMedium.copy(color = Color.White))
                            val files = Workspace.scanFiles(p).all.size
                            val size = formatSize(p.sizeBytes())
                            val time = java.text.SimpleDateFormat("MM-dd HH:mm", java.util.Locale.getDefault()).format(java.util.Date(p.lastModified()))
                            Text("${files} 文件 · $size · $time", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF888888)))
                        }
                        if (!selectionMode) IconButton(onClick = { deleteTarget = p }) { Icon(Icons.Default.Delete, null, tint = Color(0xFFFF453A)) }
                    }
                }
            }
        }
    }

    // 新建项目弹窗
    if (showCreate) AlertDialog(onDismissRequest = { showCreate = false }, title = { Text("新建项目") },
        text = { OutlinedTextField(newName, { newName = it }, singleLine = true, label = { Text("项目名称") }) },
        confirmButton = { TextButton(onClick = { val p = Workspace.createProject(context, newName); if (p != null) { onOpenProject(p); onRefresh() }; showCreate = false; newName = "" }) { Text("创建") } },
        dismissButton = { TextButton(onClick = { showCreate = false }) { Text("取消") } })

    // 单个删除确认
    deleteTarget?.let { p ->
        AlertDialog(onDismissRequest = { deleteTarget = null }, title = { Text("删除项目", color = Color.White) },
            text = { Text("确定删除项目「${p.name}」及其整个文件夹吗？\n\n${p.dir.absolutePath}\n\n此操作不可撤销。", color = Color(0xFFCCCCCC)) },
            confirmButton = { TextButton(onClick = { Workspace.deleteProject(p); deleteTarget = null; onRefresh() }) { Text("删除", color = Color(0xFFFF453A)) } },
            dismissButton = { TextButton(onClick = { deleteTarget = null }) { Text("取消") } })
    }

    // 批量删除确认
    if (batchDeleteConfirm) {
        AlertDialog(onDismissRequest = { batchDeleteConfirm = false }, title = { Text("批量删除", color = Color.White) },
            text = { Text("确定删除选中的 ${selected.size} 个项目及其文件夹吗？此操作不可撤销。", color = Color(0xFFCCCCCC)) },
            confirmButton = { TextButton(onClick = {
                selected.toList().forEach { Workspace.deleteProject(it) }
                selected.clear(); selectionMode = false; batchDeleteConfirm = false; onRefresh()
            }) { Text("删除 ${selected.size} 个", color = Color(0xFFFF453A)) } },
            dismissButton = { TextButton(onClick = { batchDeleteConfirm = false }) { Text("取消") } })
    }
}

// ============ 项目功能菜单（TIK 逻辑 + 镜像工坊风格）============

@Composable
fun ProjectMenuScreen(project: Project, onBack: () -> Unit, onPickFile: ((String) -> Unit) -> Unit, refresh: Int, onRefresh: () -> Unit) {
    var screen by remember { mutableStateOf("menu") } // menu / unpack / pack / logs
    when (screen) {
        "unpack" -> UnpackScreen(project) { screen = "menu" }
        "pack" -> PackTikScreen(project, onPickFile) { screen = "menu" }
        "logs" -> LogScreen { screen = "menu" }
        else -> {
            Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState())) {
                Row(Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 24.dp), verticalAlignment = Alignment.CenterVertically) {
                    IconButton(onBack) { Icon(Icons.Default.ArrowBack, null, tint = Color.White) }
                    Spacer(Modifier.width(8.dp))
                    Text(project.name, style = MaterialTheme.typography.titleLarge.copy(color = Color.White))
                }
                Box(Modifier.align(Alignment.CenterHorizontally).size(120.dp).background(Color(0xFF0A84FF).copy(alpha=0.12f), CircleShape), Alignment.Center) {
                    Icon(Icons.Default.Home, null, tint = Color(0xFF0A84FF), modifier = Modifier.size(56.dp))
                }
                Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
                    Spacer(Modifier.height(12.dp))
                    Text(project.name, style = MaterialTheme.typography.titleLarge.copy(color = Color.White))
                    Spacer(Modifier.height(4.dp))
                    Text("${Workspace.scanFiles(project).all.size} 个文件", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF888888)))
                }
                Spacer(Modifier.height(28.dp))

                MenuGroup("解包") {
                    MenuCard("解包列表", "扫描项目文件，自动识别类型解包", Icons.Default.List, Color(0xFF30D158)) { screen = "unpack" }
                }
                MenuGroup("打包") {
                    MenuCard("打包列表", "扫描项目目录，选文件系统/格式打包", Icons.Default.Build, Color(0xFFFF453A)) { screen = "pack" }
                }
                MenuGroup("调试") {
                    MenuCard("调试日志", "查看 Core 调用记录", Icons.Default.Menu, Color(0xFFFF9F0A)) { screen = "logs" }
                }
                Spacer(Modifier.height(32.dp))
            }
        }
    }
}

@Composable
fun MenuGroup(title: String, content: @Composable ColumnScope.() -> Unit) {
    Text(title, style = MaterialTheme.typography.titleSmall.copy(color = Color(0xFF888888)), modifier = Modifier.padding(horizontal = 20.dp, vertical = 8.dp))
    Card(Modifier.fillMaxWidth().padding(horizontal = 16.dp), colors = CardDefaults.cardColors(containerColor = Color(0xFF1C1C1E)), shape = RoundedCornerShape(16.dp)) {
        Column(Modifier.padding(8.dp), content = content)
    }
    Spacer(Modifier.height(16.dp))
}

@Composable
fun MenuCard(title: String, subtitle: String, icon: ImageVector, color: Color, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable { onClick() }.padding(12.dp), verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(44.dp).background(color.copy(alpha = 0.15f), RoundedCornerShape(10.dp)), Alignment.Center) { Icon(icon, null, tint = color, modifier = Modifier.size(24.dp)) }
        Spacer(Modifier.width(16.dp))
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.titleMedium.copy(color = Color.White))
            Text(subtitle, style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF888888)))
        }
        Icon(Icons.Default.ArrowForward, null, tint = Color(0xFF666666))
    }
}

// ============ 通用实时日志面板 ============

@Composable
fun LiveLogPanel(modifier: Modifier = Modifier) {
    val context = LocalContext.current
    var log by remember { mutableStateOf(Core.dumpLog()) }
    var expanded by remember { mutableStateOf(true) }

    // 每 500ms 自动刷新
    LaunchedEffect(Unit) {
        while (true) {
            delay(500)
            log = Core.dumpLog()
        }
    }

    Card(modifier = modifier.fillMaxWidth(), colors = CardDefaults.cardColors(containerColor = Color(0xFF0D0D0D)), shape = RoundedCornerShape(12.dp)) {
        Column(modifier = Modifier.padding(12.dp)) {
            Row(modifier = Modifier.fillMaxWidth().clickable { expanded = !expanded }, verticalAlignment = Alignment.CenterVertically) {
                Text("📋 实时日志", style = MaterialTheme.typography.titleSmall.copy(color = Color(0xFFBB86FC)))
                Spacer(Modifier.weight(1f))
                Text("${log.lines().size} 行", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF666666)))
                IconButton(onClick = {
                    val cb = androidx.compose.ui.platform.LocalClipboardManager
                    // 用 context clipboard
                    val cm = context.getSystemService(android.content.ClipboardManager::class.java)
                    cm?.setPrimaryClip(android.content.ClipData.newPlainText("log", log))
                    Toast.makeText(context, "日志已复制", Toast.LENGTH_SHORT).show()
                }) { Icon(Icons.Default.List, null, tint = Color(0xFF888888), modifier = Modifier.size(18.dp)) }
                Icon(if (expanded) Icons.Default.ArrowBack else Icons.Default.ArrowForward, null, tint = Color(0xFF888888), modifier = Modifier.size(18.dp))
            }
            if (expanded) {
                Spacer(Modifier.height(8.dp))
                Box(modifier = Modifier.fillMaxWidth().heightIn(max = 200.dp).background(Color(0xFF000000), RoundedCornerShape(8.dp))) {
                    LazyColumn(modifier = Modifier.fillMaxSize().padding(8.dp)) {
                        items(log.lines()) { line ->
                            val color = when {
                                line.contains("ERROR") || line.contains("CRASH") -> Color(0xFFFF453A)
                                line.contains("OK") -> Color(0xFF30D158)
                                line.contains("CALL") -> Color(0xFF0A84FF)
                                line.contains("WARN") -> Color(0xFFFF9F0A)
                                else -> Color(0xFF888888)
                            }
                            Text(line, color = color, fontSize = 10.sp, fontFamily = FontFamily.Monospace)
                        }
                    }
                }
            }
        }
    }
}

// ============ 解包页（TIK 风格：分解弹窗）============

@Composable
fun UnpackScreen(project: Project, onBack: () -> Unit) {
    val context = LocalContext.current
    var refresh by remember { mutableIntStateOf(0) }
    var result by remember { mutableStateOf("") }
    var dialog by remember { mutableStateOf<String?>(null) } // img / br / dat / payload / super
    val detected = remember(refresh) { TikLogic.detectUnpackFiles(project, context) }

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            IconButton(onBack) { Icon(Icons.Default.ArrowBack, null, tint = Color.White) }
            Text("解包", style = MaterialTheme.typography.titleLarge.copy(color = Color.White))
        }
        Spacer(Modifier.height(4.dp))
        Text("选择功能，从工作区选择文件解包", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF888888)))
        Spacer(Modifier.height(16.dp))

        // 功能入口（类似镜像工坊/TIK 的分解菜单）
        MenuGroup("分解") {
            MenuCard("分解 img", "自动识别 img 文件系统格式并解包 (${detected.count { it.kind == TikLogic.FileKind.IMG_FS || it.kind == TikLogic.FileKind.IMG_SPARSE }})", Icons.Default.Image, Color(0xFF30D158)) { dialog = "img" }
            MenuCard("分解 br", "解包 .new.dat.br (${detected.count { it.kind == TikLogic.FileKind.BR }})", Icons.Default.List, Color(0xFF30D158)) { dialog = "br" }
            MenuCard("分解 dat", "解包 .new.dat (${detected.count { it.kind == TikLogic.FileKind.DAT }})", Icons.Default.Menu, Color(0xFF30D158)) { dialog = "dat" }
            MenuCard("分解 payload", "提取 payload.bin 分区 (${detected.count { it.kind == TikLogic.FileKind.PAYLOAD }})", Icons.Default.Download, Color(0xFF30D158)) { dialog = "payload" }
            MenuCard("分解 super", "提取 super.img 动态分区 (${detected.count { it.kind == TikLogic.FileKind.SUPER }})", Icons.Default.Star, Color(0xFF30D158)) { dialog = "super" }
        }
        Spacer(Modifier.height(16.dp))
        Card(Modifier.fillMaxWidth(), colors = CardDefaults.cardColors(containerColor = Color(0xFF1C1C1E))) {
            Text(result.ifEmpty { "点上方功能开始解包" }, Modifier.padding(16.dp), style = MaterialTheme.typography.bodySmall.copy(color = Color.White, fontFamily = FontFamily.Monospace))
        }
        Spacer(Modifier.height(12.dp))
        LiveLogPanel()
    }

    // 分解弹窗
    dialog?.let { kind ->
        UnpackDialog(kind = kind, detected = detected, project = project, onDismiss = { dialog = null }, onConfirm = { selected, deleteSrc ->
            val lines = selected.map { TikLogic.unpack(project, it) }
            if (deleteSrc) selected.forEach { it.file.delete() }
            result = lines.joinToString("\n")
            refresh++; dialog = null
        })
    }
}

@Composable
fun UnpackDialog(kind: String, detected: List<TikLogic.DetectedFile>, project: Project, onDismiss: () -> Unit, onConfirm: (List<TikLogic.DetectedFile>, Boolean) -> Unit) {
    var deleteSrc by remember { mutableStateOf(false) }
    val selected = remember { mutableStateListOf<TikLogic.DetectedFile>() }
    val title = when (kind) { "img" -> "分解 img"; "br" -> "分解 br"; "dat" -> "分解 dat"; "payload" -> "分解 payload"; "super" -> "分解 super"; else -> "分解" }
    val filtered = detected.filter {
        when (kind) {
            "img" -> it.kind == TikLogic.FileKind.IMG_FS || it.kind == TikLogic.FileKind.IMG_SPARSE
            "br" -> it.kind == TikLogic.FileKind.BR
            "dat" -> it.kind == TikLogic.FileKind.DAT
            "payload" -> it.kind == TikLogic.FileKind.PAYLOAD
            "super" -> it.kind == TikLogic.FileKind.SUPER
            else -> false
        }
    }

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(title, color = Color.White) },
        text = {
            Column(modifier = Modifier.heightIn(max = 420.dp).verticalScroll(rememberScrollState())) {
                // 删除源文件勾选
                Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.clickable { deleteSrc = !deleteSrc }) {
                    Checkbox(checked = deleteSrc, onCheckedChange = { deleteSrc = it })
                    Text("删除源文件", color = Color.White)
                }
                Spacer(Modifier.height(12.dp))
                Text("请选择文件（支持多选）:", style = MaterialTheme.typography.bodyMedium.copy(color = Color.White))
                Spacer(Modifier.height(8.dp))
                if (filtered.isEmpty()) Text("工作区中没有 ${title.removePrefix("分解 ")} 文件", color = Color(0xFF888888))
                filtered.forEach { item ->
                    val isSel = selected.contains(item)
                    Row(modifier = Modifier.fillMaxWidth().clickable {
                        if (isSel) selected.remove(item) else selected.add(item)
                    }.padding(vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(checked = isSel, onCheckedChange = { if (it) selected.add(item) else selected.remove(item) })
                        Spacer(Modifier.width(8.dp))
                        Column(Modifier.weight(1f)) {
                            Text(item.file.name, style = MaterialTheme.typography.bodyMedium.copy(color = Color.White), maxLines = 1)
                            Text("${item.file.length()/1024} KB", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF888888)))
                        }
                        Text("<${item.typeLabel}>", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF0A84FF), fontFamily = FontFamily.Monospace))
                    }
                }
                Spacer(Modifier.height(8.dp))
                Text("识别项目目录中的文件，自动识别格式分解", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF888888)))
            }
        },
        confirmButton = { TextButton(onClick = { onConfirm(selected.toList(), deleteSrc) }) { Text("确定") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } }
    )
}

// ============ 打包页（TIK packChoo：合成弹窗）============

@Composable
fun PackTikScreen(project: Project, onPickFile: ((String) -> Unit) -> Unit, onBack: () -> Unit) {
    val context = LocalContext.current
    var refresh by remember { mutableIntStateOf(0) }
    var result by remember { mutableStateOf("") }
    var showDialog by remember { mutableStateOf(false) }
    val dirs = remember(refresh) { TikLogic.detectPackDirs(project) }
    val allDirCount = TikLogic.allDirs(project).size

    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            IconButton(onBack) { Icon(Icons.Default.ArrowBack, null, tint = Color.White) }
            Text("打包", style = MaterialTheme.typography.titleLarge.copy(color = Color.White))
        }
        Spacer(Modifier.height(4.dp))
        Text("从工作区目录合成镜像", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF888888)))
        Spacer(Modifier.height(16.dp))

        MenuGroup("合成") {
            MenuCard("合成 img-dat-br", "选择目录打包为 img/dat/br (${dirs.size})", Icons.Default.Build, Color(0xFFFF453A)) { showDialog = true }
        }
        if (allDirCount > dirs.size) {
            Text("ℹ️ ${allDirCount - dirs.size} 个目录未被识别为分区（非解包产生，已忽略）", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFFFF9F0A)), modifier = Modifier.padding(horizontal = 20.dp))
        }
        Spacer(Modifier.height(16.dp))
        Card(Modifier.fillMaxWidth(), colors = CardDefaults.cardColors(containerColor = Color(0xFF1C1C1E))) {
            Text(result.ifEmpty { "点上方功能开始打包" }, Modifier.padding(16.dp), style = MaterialTheme.typography.bodySmall.copy(color = Color.White, fontFamily = FontFamily.Monospace))
        }
        Spacer(Modifier.height(12.dp))
        LiveLogPanel()
    }

    if (showDialog) {
        PackDialog(
            dirs = dirs, project = project,
            onDismiss = { showDialog = false },
            onConfirm = { selected, deleteSrc, outFormat, blockSize, sizeMode, customSize, brQuality, fsOverride, erofsAlgo, erofsLevel ->
                val lines = selected.map { d ->
                    val fs = if (fsOverride >= 0) fsOverride else d.fsType
                    val size = TikLogic.calcSizeMb(project, d, sizeMode, customSize, blockSize, fs)
                    val r = TikLogic.pack(project, d, outFormat, blockSize, size, context, brQuality, fsOverride, erofsAlgo, erofsLevel)
                    if (deleteSrc) d.dir.deleteRecursively()
                    r
                }
                result = lines.joinToString("\n"); refresh++; showDialog = false
            }
        )
    }
}

@Composable
fun PackDialog(
    dirs: List<TikLogic.PackDir>, project: Project,
    onDismiss: () -> Unit,
    onConfirm: (List<TikLogic.PackDir>, Boolean, Int, Int, Int, Long, Int, Int, String, Int) -> Unit
) {
    var deleteSrc by remember { mutableStateOf(false) }
    val selected = remember { mutableStateListOf<TikLogic.PackDir>() }
    var outFormat by remember { mutableIntStateOf(0) }   // 0=img,1=dat,2=br
    var fsMode by remember { mutableIntStateOf(0) }       // 0=跟随目录,1=ext4,2=erofs,3=f2fs
    var blockSize by remember { mutableIntStateOf(4096) } // TIK 默认
    var brQuality by remember { mutableIntStateOf(1) }    // TIK 默认
    var erofsAlgo by remember { mutableIntStateOf(0) }    // 0=none,1=lz4hc,2=zstd
    var erofsLevel by remember { mutableIntStateOf(8) }
    var sizeMode by remember { mutableIntStateOf(0) }
    var customSize by remember { mutableStateOf("") }
    val fmtNames = listOf("img", "dat", "br")
    val fsNames = listOf("ext4", "erofs", "f2fs")
    val erosNames = listOf("none", "lz4hc", "zstd")

    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("合成 img-dat-br", color = Color.White) },
        text = {
            Column(modifier = Modifier.heightIn(max = 500.dp).verticalScroll(rememberScrollState())) {
                Row(verticalAlignment = Alignment.CenterVertically, modifier = Modifier.clickable { deleteSrc = !deleteSrc }) {
                    Checkbox(checked = deleteSrc, onCheckedChange = { deleteSrc = it })
                    Text("删除源目录", color = Color.White)
                }
                Spacer(Modifier.height(10.dp))
                Text("请选择目录（支持多选）:", style = MaterialTheme.typography.bodyMedium.copy(color = Color.White))
                Spacer(Modifier.height(6.dp))
                if (dirs.isEmpty()) Text("没有可打包目录（先解包产生分区目录）", color = Color(0xFF888888))
                dirs.forEach { d ->
                    val isSel = selected.contains(d)
                    Row(modifier = Modifier.fillMaxWidth().clickable { if (isSel) selected.remove(d) else selected.add(d) }.padding(vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(checked = isSel, onCheckedChange = { if (it) selected.add(d) else selected.remove(d) })
                        Spacer(Modifier.width(8.dp))
                        Column(Modifier.weight(1f)) {
                            Text(d.dir.name, style = MaterialTheme.typography.bodyMedium.copy(color = Color.White), maxLines = 1)
                            Text("${d.dir.listFiles()?.size ?: 0} 项 · 实际 ${TikLogic.dirSizeMb(d.dir)}MB", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF888888)))
                        }
                        Text("<${fsNames.getOrNull(d.fsType)}>", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFFFF453A), fontFamily = FontFamily.Monospace))
                    }
                }
                Divider(Modifier.padding(vertical = 8.dp), color = Color(0xFF333333))
                Text("打包方式 (文件系统):", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFFBB86FC)))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    listOf("跟随目录", "ext4", "erofs", "f2fs").forEachIndexed { i, n ->
                        FilterChip(selected = fsMode == i, onClick = { fsMode = i }, label = { Text(n) })
                        Spacer(Modifier.width(4.dp))
                    }
                }
                Text("注：选 ext4/erofs/f2fs 则覆盖目录原标签", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF666666)))
                Spacer(Modifier.height(6.dp))
                Text("打包格式:", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFFBB86FC)))
                Row { fmtNames.forEachIndexed { i, n -> FilterChip(selected = outFormat == i, onClick = { outFormat = i }, label = { Text(n) }); Spacer(Modifier.width(4.dp)) } }
                Spacer(Modifier.height(6.dp))
                Text("块大小: $blockSize", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFFBB86FC)))
                Row(verticalAlignment = Alignment.CenterVertically) { listOf(1024,2048,4096,8192).forEach { bs -> FilterChip(selected = blockSize == bs, onClick = { blockSize = bs }, label = { Text("$bs", fontSize = 11.sp) }); Spacer(Modifier.width(2.dp)) } }
                Spacer(Modifier.height(6.dp))
                Text("打包大小:", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFFBB86FC)))
                Row { listOf("自动","原大小","指定").forEachIndexed { i,n -> FilterChip(selected = sizeMode == i, onClick = { sizeMode = i }, label = { Text(n) }); Spacer(Modifier.width(4.dp)) } }
                if (sizeMode == 2) OutlinedTextField(customSize, { customSize = it }, label = { Text("MB") }, singleLine = true)
                Spacer(Modifier.height(6.dp))
                Text("br 压缩等级: $brQuality", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFFBB86FC)))
                Slider(value = brQuality.toFloat(), onValueChange = { brQuality = it.toInt() }, valueRange = 1f..9f, steps = 7)
                Spacer(Modifier.height(6.dp))
                Text("erofs 压缩: ${erosNames[erofsAlgo]},${erofsLevel}", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFFBB86FC)))
                Row { erosNames.forEachIndexed { i,n -> FilterChip(selected = erofsAlgo == i, onClick = { erofsAlgo = i }, label = { Text(n) }); Spacer(Modifier.width(4.dp)) } }
                Text("注：lz4hc 压缩已支持（level 1-12）；none=不压缩", style = MaterialTheme.typography.bodySmall.copy(color = Color(0xFF30D158)))
            }
        },
        confirmButton = { TextButton(onClick = { onConfirm(selected.toList(), deleteSrc, outFormat, blockSize, sizeMode, customSize.toLongOrNull() ?: 0L, brQuality, fsMode - 1, erosNames[erofsAlgo], erofsLevel) }) { Text("确定") } },
        dismissButton = { TextButton(onClick = onDismiss) { Text("取消") } }
    )
}

// ============ 关于 / 日志 ============

@Composable
fun AboutScreen() {
    var core by remember { mutableStateOf("") }
    LaunchedEffect(Unit) { try { core = Core.coreVersionLogged() } catch (_: Throwable) {} }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(24.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Spacer(Modifier.height(48.dp)); Text("📦", fontSize = 72.sp); Spacer(Modifier.height(16.dp))
        Text("ImagePlafrom", style = MaterialTheme.typography.headlineMedium.copy(color = Color.White, fontWeight = FontWeight.Bold))
        Text("Alpha-α", style = MaterialTheme.typography.titleMedium.copy(color = Color(0xFF0A84FF)))
        Spacer(Modifier.height(32.dp))
        InfoRow2("Core", core); InfoRow2("包名", "SandroneDevTeam.ImagePlafrom"); InfoRow2("架构", "Rust Core + Kotlin"); InfoRow2("文件系统", "ext4 / erofs / f2fs")
    }
}

@Composable fun InfoRow2(label: String, value: String) { Row(Modifier.fillMaxWidth().padding(vertical = 8.dp), horizontalArrangement = Arrangement.SpaceBetween) { Text(label, color = Color(0xFF888888)); Text(value, color = Color.White) } }

@Composable
fun LogScreen(onBack: () -> Unit) {
    val clipboard = LocalClipboardManager.current
    val context = LocalContext.current
    var log by remember { mutableStateOf(Core.dumpLog()) }
    Column(Modifier.fillMaxSize().padding(16.dp)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            IconButton(onBack) { Icon(Icons.Default.ArrowBack, null, tint = Color.White) }
            Button(onClick = { log = Core.dumpLog() }) { Text("刷新") }; Spacer(Modifier.width(8.dp))
            Button(onClick = { clipboard.setText(AnnotatedString(log)); Toast.makeText(context,"已复制",Toast.LENGTH_SHORT).show() }) { Text("复制") }
        }
        Spacer(Modifier.height(12.dp))
        LazyColumn(Modifier.fillMaxSize().background(Color(0xFF1C1C1E)).padding(8.dp)) { items(log.lines()) { Text(it, color = Color(0xFFAAAAAA), fontSize = 11.sp, fontFamily = FontFamily.Monospace) } }
    }
}

@Preview(showBackground = false)
@Composable fun DefaultPreview() { ImagePlafromTheme { Text("ImagePlafrom Alpha-α", color = Color(0xFF0A84FF), modifier = Modifier.padding(16.dp)) } }
