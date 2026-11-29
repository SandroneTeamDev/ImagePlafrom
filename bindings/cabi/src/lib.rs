//! ImagePlafrom Core 的 JNI 绑定
//!
//! 所有 JNI 函数用 catch_value 包裹，Rust panic 被转成默认值返回，
//! 避免 panic 跨 FFI 边界导致 App 闪退（SIGABRT）。

use imageplafrom_core::{banner, detect_format, detect_from_bytes, dat, dsu, fs, image, superimg, VERSION};
use jni::objects::{JClass, JString};
use jni::sys::{jboolean, jint, jlong, jstring};
use jni::JNIEnv;
use std::path::Path;

fn err_to_jstring<'local>(env: &mut JNIEnv<'local>, e: impl std::fmt::Display) -> jstring {
    let msg = format!("ERROR: {}", e);
    env.new_string(msg).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
}

/// 捕获 panic；panic 时返回 default
fn catch<T, F>(default: T, f: F) -> T
where F: FnOnce() -> T {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(v) => v,
        Err(_) => default,
    }
}

/// 捕获 panic 返回 jstring；panic 时返回错误字符串
fn catch_str<'local, F>(env: &mut JNIEnv<'local>, f: F) -> jstring
where F: FnOnce(&mut JNIEnv<'local>) -> jstring {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(env))) {
        Ok(v) => v,
        Err(_) => err_to_jstring(env, "Core panic"),
    }
}

fn get_str<'local>(env: &mut JNIEnv<'local>, s: &JString<'local>) -> Option<String> {
    env.get_string(s).ok().map(|v| v.into())
}

// ============ 版本/能力 ============

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_coreVersion<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>,
) -> jstring {
    catch_str(&mut env, |env| env.new_string(VERSION).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut()))
}

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_banner<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>,
) -> jstring {
    catch_str(&mut env, |env| env.new_string(banner()).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut()))
}

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_supportedFormats<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>,
) -> jstring {
    catch_str(&mut env, |env| {
        let list = imageplafrom_core::contract::supported_formats().join("\n");
        env.new_string(list).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
    })
}

// ============ 格式探测 ============

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_detectFormat<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, path: JString<'local>,
) -> jstring {
    catch_str(&mut env, |env| {
        let path_str = match get_str(env, &path) { Some(s) => s, None => return err_to_jstring(env, "JString 读取失败") };
        match detect_format(Path::new(&path_str)) {
            Ok(fmt) => env.new_string(fmt.as_str()).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut()),
            Err(e) => err_to_jstring(env, e),
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_detectFormatBytes<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, bytes: jni::objects::JByteArray<'local>,
) -> jstring {
    catch_str(&mut env, |env| {
        let data = match env.convert_byte_array(&bytes) { Ok(d) => d, Err(e) => return err_to_jstring(env, e) };
        let fmt = detect_from_bytes(&data);
        env.new_string(fmt.as_str()).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
    })
}

// ============ gzip / DSU ============

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_gzipOriginalSize<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, path: JString<'local>,
) -> jlong {
    catch(-1i64, || {
        let path_str = match get_str(&mut env, &path) { Some(s) => s, None => return -1 };
        dsu::gzip_original_size(Path::new(&path_str)).map(|v| v as jlong).unwrap_or(-1)
    })
}

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_checkAlignment<'local>(
    _env: JNIEnv<'local>, _class: JClass<'local>, size: jlong,
) -> jboolean {
    catch(0, || dsu::check_alignment(size as u64).is_ok() as jboolean)
}

// ============ sparse ============

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_isSparse<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, path: JString<'local>,
) -> jboolean {
    catch(0, || {
        let path_str = match get_str(&mut env, &path) { Some(s) => s, None => return 0 };
        image::sparse::is_sparse(Path::new(&path_str)).unwrap_or(false) as jboolean
    })
}

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_unsparse<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, input: JString<'local>, output: JString<'local>,
) -> jlong {
    catch(-1i64, || {
        let input_str = match get_str(&mut env, &input) { Some(s) => s, None => return -1 };
        let output_str = match get_str(&mut env, &output) { Some(s) => s, None => return -1 };
        image::sparse::unsparse_file(Path::new(&input_str), Path::new(&output_str)).map(|v| v as jlong).unwrap_or(-1)
    })
}

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_sparsePack<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, input: JString<'local>, output: JString<'local>, block_size: jint,
) -> jlong {
    catch(-1i64, || {
        let input_str = match get_str(&mut env, &input) { Some(s) => s, None => return -1 };
        let output_str = match get_str(&mut env, &output) { Some(s) => s, None => return -1 };
        image::sparse::sparse_file(Path::new(&input_str), Path::new(&output_str), block_size as u32).map(|v| v as jlong).unwrap_or(-1)
    })
}

// ============ OTA payload ============

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_listPartitions<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, payload: JString<'local>,
) -> jstring {
    catch_str(&mut env, |env| {
        let path_str = match get_str(env, &payload) { Some(s) => s, None => return err_to_jstring(env, "JString 读取失败") };
        match image::payload::list_partitions(Path::new(&path_str)) {
            Ok(parts) => {
                let names: Vec<String> = parts.iter().map(|p| format!("{} {}MB", p.name, p.size / 1024 / 1024)).collect();
                env.new_string(names.join("\n")).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
            }
            Err(e) => err_to_jstring(env, e),
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_extractPartition<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, payload: JString<'local>, partition: JString<'local>, output: JString<'local>,
) -> jint {
    catch(-1, || {
        let payload_str = match get_str(&mut env, &payload) { Some(s) => s, None => return -1 };
        let part_str = match get_str(&mut env, &partition) { Some(s) => s, None => return -1 };
        let output_str = match get_str(&mut env, &output) { Some(s) => s, None => return -1 };
        let manifest = match image::payload::parse_manifest(Path::new(&payload_str)) { Ok(m) => m, Err(_) => return -2 };
        let part = match manifest.partitions.iter().find(|p| p.name == part_str) { Some(p) => p, None => return -3 };
        match image::payload::extract_partition(Path::new(&payload_str), &manifest, part, Path::new(&output_str)) {
            Ok(_) => 0, Err(_) => -4,
        }
    })
}

// ============ super.img ============

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_listSuperPartitions<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, super_img: JString<'local>,
) -> jstring {
    catch_str(&mut env, |env| {
        let path_str = match get_str(env, &super_img) { Some(s) => s, None => return err_to_jstring(env, "JString 读取失败") };
        match superimg::read_lp_metadata(Path::new(&path_str)) {
            Ok(Some(meta)) => {
                let names: Vec<String> = meta.partitions.iter().map(|p| format!("{} {}MB", p.name, p.num_bytes() / 1024 / 1024)).collect();
                env.new_string(names.join("\n")).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
            }
            Ok(None) => err_to_jstring(env, "未找到 LP metadata"),
            Err(e) => err_to_jstring(env, e),
        }
    })
}

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_unpackSuper<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, super_img: JString<'local>, output_dir: JString<'local>,
) -> jint {
    catch(-1, || {
        let img_str = match get_str(&mut env, &super_img) { Some(s) => s, None => return -1 };
        let dir_str = match get_str(&mut env, &output_dir) { Some(s) => s, None => return -1 };
        match superimg::unpack_super(Path::new(&img_str), Path::new(&dir_str), None) { Ok(_) => 0, Err(_) => -2 }
    })
}

// ============ dat/br ============

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_unpackDatBr<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, br_path: JString<'local>, transfer_path: JString<'local>, output: JString<'local>,
) -> jlong {
    catch(-1i64, || {
        let br_str = match get_str(&mut env, &br_path) { Some(s) => s, None => return -1 };
        let transfer_str = match get_str(&mut env, &transfer_path) { Some(s) => s, None => return -1 };
        let out_str = match get_str(&mut env, &output) { Some(s) => s, None => return -1 };
        dat::unpack_br_to_img(Path::new(&br_str), Path::new(&transfer_str), Path::new(&out_str)).map(|v| v as jlong).unwrap_or(-1)
    })
}

// ============ 文件系统解包 ============

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_extractExt4<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, image: JString<'local>, output_dir: JString<'local>,
) -> jint {
    catch(-1, || {
        let img_str = match get_str(&mut env, &image) { Some(s) => s, None => return -1 };
        let dir_str = match get_str(&mut env, &output_dir) { Some(s) => s, None => return -1 };
        fs::extract_ext4(Path::new(&img_str), Path::new(&dir_str)).map(|v| v as jint).unwrap_or(-1)
    })
}

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_extractErofs<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, image: JString<'local>, output_dir: JString<'local>,
) -> jint {
    catch(-1, || {
        let img_str = match get_str(&mut env, &image) { Some(s) => s, None => return -1 };
        let dir_str = match get_str(&mut env, &output_dir) { Some(s) => s, None => return -1 };
        fs::extract_erofs(Path::new(&img_str), Path::new(&dir_str)).map(|v| v as jint).unwrap_or(-1)
    })
}

#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_extractF2fs<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, image: JString<'local>, output_dir: JString<'local>,
) -> jint {
    catch(-1, || {
        let img_str = match get_str(&mut env, &image) { Some(s) => s, None => return -1 };
        let dir_str = match get_str(&mut env, &output_dir) { Some(s) => s, None => return -1 };
        fs::extract_f2fs(Path::new(&img_str), Path::new(&dir_str)).map(|v| v as jint).unwrap_or(-1)
    })
}

// ============ 打包（目录/镜像 → img/dat/br/sparse） ============

/// 自动计算目录打包大小（MB）
#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_autoSize<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>, src_dir: JString<'local>,
) -> jlong {
    catch(-1i64, || {
        let src = match get_str(&mut env, &src_dir) { Some(s) => s, None => return -1 };
        imageplafrom_core::fs::writer::auto_size_mb(std::path::Path::new(&src))
            .map(|v| v as jlong).unwrap_or(-1)
    })
}

/// 从目录构建文件系统镜像
/// fs_type: 0=ext2, 1=ext3, 2=ext4, 3=erofs, 4=f2fs
#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_buildFsImage<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>,
    src_dir: JString<'local>, output: JString<'local>, fs_type: jint, block_size: jint, size_mb: jlong,
) -> jlong {
    catch(-1i64, || {
        let src = match get_str(&mut env, &src_dir) { Some(s) => s, None => return -1 };
        let out = match get_str(&mut env, &output) { Some(s) => s, None => return -1 };
        use imageplafrom_core::fs::writer::FsType;
        let fst = match fs_type {
            0 => FsType::Ext2, 1 => FsType::Ext3, 2 => FsType::Ext4,
            3 => FsType::Erofs, 4 => FsType::F2fs, _ => return -2,
        };
        match imageplafrom_core::fs::writer::build_image(
            std::path::Path::new(&src), std::path::Path::new(&out),
            fst, block_size as u32, size_mb as u64,
        ) {
            Ok(v) => v as jlong,
            Err(e) => { eprintln!("buildFsImage error: {}", e); -3 }
        }
    })
}

/// img → dat (transfer.list + new.dat)
#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_packImgToDat<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>,
    img: JString<'local>, transfer: JString<'local>, dat: JString<'local>,
) -> jlong {
    catch(-1i64, || {
        let img_s = match get_str(&mut env, &img) { Some(s) => s, None => return -1 };
        let tr_s = match get_str(&mut env, &transfer) { Some(s) => s, None => return -1 };
        let dat_s = match get_str(&mut env, &dat) { Some(s) => s, None => return -1 };
        match imageplafrom_core::dat::img2sdat(
            std::path::Path::new(&img_s), std::path::Path::new(&tr_s), std::path::Path::new(&dat_s),
        ) {
            Ok(v) => v as jlong, Err(_) => -1,
        }
    })
}

/// dat → br（brotli 压缩，quality 1-11）
#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_compressBr<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>,
    dat: JString<'local>, br: JString<'local>, quality: jint,
) -> jlong {
    catch(-1i64, || {
        let dat_s = match get_str(&mut env, &dat) { Some(s) => s, None => return -1 };
        let br_s = match get_str(&mut env, &br) { Some(s) => s, None => return -1 };
        match imageplafrom_core::dat::compress_br(
            std::path::Path::new(&dat_s), std::path::Path::new(&br_s), quality as u32,
        ) {
            Ok(v) => v as jlong, Err(_) => -1,
        }
    })
}

/// img → sparse
#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_packImgToSparse<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>,
    img: JString<'local>, sparse: JString<'local>, block_size: jint,
) -> jlong {
    catch(-1i64, || {
        let img_s = match get_str(&mut env, &img) { Some(s) => s, None => return -1 };
        let sp_s = match get_str(&mut env, &sparse) { Some(s) => s, None => return -1 };
        match imageplafrom_core::image::sparse::sparse_file(
            std::path::Path::new(&img_s), std::path::Path::new(&sp_s), block_size as u32,
        ) {
            Ok(v) => v as jlong, Err(_) => -1,
        }
    })
}

// ============ 补充：DAT/BR 单独操作 ============

/// sdat2img: transfer.list + new.dat → raw img
#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_sdat2img<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>,
    transfer: JString<'local>, data: JString<'local>, output: JString<'local>,
) -> jlong {
    catch(-1i64, || {
        let tr = match get_str(&mut env, &transfer) { Some(s) => s, None => return -1 };
        let dt = match get_str(&mut env, &data) { Some(s) => s, None => return -1 };
        let out = match get_str(&mut env, &output) { Some(s) => s, None => return -1 };
        dat::transfer::sdat2img(Path::new(&tr), Path::new(&dt), Path::new(&out))
            .map(|v| v as jlong).unwrap_or(-1)
    })
}

/// 单独解压 br（brotli）到 dat
#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_decompressBr<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>,
    br: JString<'local>, output: JString<'local>,
) -> jlong {
    catch(-1i64, || {
        let b = match get_str(&mut env, &br) { Some(s) => s, None => return -1 };
        let out = match get_str(&mut env, &output) { Some(s) => s, None => return -1 };
        dat::transfer::decompress_br(Path::new(&b), Path::new(&out))
            .map(|v| v as jlong).unwrap_or(-1)
    })
}

/// 一步打包：img → transfer.list + new.dat + new.dat.br
#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_packImgToBr<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>,
    img: JString<'local>, transfer: JString<'local>, data: JString<'local>, br: JString<'local>, quality: jint,
) -> jlong {
    catch(-1i64, || {
        let i = match get_str(&mut env, &img) { Some(s) => s, None => return -1 };
        let tr = match get_str(&mut env, &transfer) { Some(s) => s, None => return -1 };
        let dt = match get_str(&mut env, &data) { Some(s) => s, None => return -1 };
        let b = match get_str(&mut env, &br) { Some(s) => s, None => return -1 };
        match dat::pack::pack_img_to_br(
            Path::new(&i), Path::new(&tr), Path::new(&dt), Path::new(&b), quality as u32,
        ) {
            Ok((_, compressed)) => compressed as jlong,
            Err(_) => -1,
        }
    })
}

/// 增量 OTA 提取分区（用旧镜像作为源）
#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_extractPartitionDiff<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>,
    payload: JString<'local>, partition: JString<'local>, old_image: JString<'local>, output: JString<'local>,
) -> jint {
    catch(-1, || {
        let p = match get_str(&mut env, &payload) { Some(s) => s, None => return -1 };
        let part_name = match get_str(&mut env, &partition) { Some(s) => s, None => return -1 };
        let old = match get_str(&mut env, &old_image) { Some(s) => s, None => return -1 };
        let out = match get_str(&mut env, &output) { Some(s) => s, None => return -1 };
        let manifest = match image::payload::parse_manifest(Path::new(&p)) { Ok(m) => m, Err(_) => return -2 };
        let part = match manifest.partitions.iter().find(|x| x.name == part_name) { Some(x) => x, None => return -3 };
        match image::payload::extract_partition_diff(Path::new(&p), &manifest, part, Path::new(&old), Path::new(&out)) {
            Ok(_) => 0, Err(_) => -4,
        }
    })
}

/// EROFS 压缩打包：algo="none"/"lz4hc", level=1-12
#[no_mangle]
pub extern "system" fn Java_SandroneDevTeam_ImagePlafrom_Core_buildErofsCompressed<'local>(
    mut env: JNIEnv<'local>, _class: JClass<'local>,
    src_dir: JString<'local>, output: JString<'local>, block_size: jint,
    algo: JString<'local>, level: jint,
) -> jlong {
    #[cfg(feature = "erofs-compress")]
    {
        catch(-1i64, || {
            let src = match get_str(&mut env, &src_dir) { Some(s) => s, None => return -1 };
            let out = match get_str(&mut env, &output) { Some(s) => s, None => return -1 };
            let alg = match get_str(&mut env, &algo) { Some(s) => s, None => return -1 };
            match imageplafrom_core::fs::erofs_writer::build_erofs_with_compression(
                Path::new(&src), Path::new(&out), block_size as u32, &alg, level as u8,
            ) {
                Ok(v) => v as jlong,
                Err(e) => { eprintln!("buildErofsCompressed error: {}", e); -2 }
            }
        })
    }
    #[cfg(not(feature = "erofs-compress"))]
    { let _ = (&mut env, &src_dir, &output, &block_size, &algo, &level); -1 }
}
