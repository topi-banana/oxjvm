//! `java.io.File` and the file-backed streams, over the host [`FileSystem`] boundary.

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use oxjvm_classfile::flags::*;
use oxjvm_platform::{FileKind, FileMetadata};
use oxjvm_vm::{ArrayComponent, ObjectRef, Value, Vm, VmError};

use crate::{
    boolean, class, field, int, long, long_arg, method, object, receiver, ref_arg, string_arg, void,
};

// -------------------------------------------------------------------------------------------
// java.io.File / java.io.FileFilter
// -------------------------------------------------------------------------------------------

/// `java.io.FileFilter`: tests whether a path name should be accepted.
pub(crate) const FILE_FILTER: oxjvm_vm::NativeClass = class(
    "java/io/FileFilter",
    Some("java/lang/Object"),
    &[],
    ACC_PUBLIC | ACC_INTERFACE | ACC_ABSTRACT,
    &[],
    &[method(
        "accept",
        "(Ljava/io/File;)Z",
        ACC_PUBLIC | ACC_ABSTRACT,
        crate::lang::abstract_method_pub,
    )],
    None,
);

const FILE_METHODS: [oxjvm_vm::NativeMethodDef; 55] = [
    method(
        "<init>",
        "(Ljava/lang/String;)V",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = string_arg(vm, args[1])?;
            file_init_path(vm, receiver(args), path)
        },
    ),
    method(
        "<init>",
        "(Ljava/lang/String;Ljava/lang/String;)V",
        ACC_PUBLIC,
        |vm, _, args| {
            let child = string_arg(vm, args[2])?;
            let path = if ref_arg(args, 1).is_null() {
                child
            } else {
                let parent = string_arg(vm, args[1])?;
                resolve_paths(&parent, &child)
            };
            file_init_path(vm, receiver(args), path)
        },
    ),
    method(
        "<init>",
        "(Ljava/io/File;Ljava/lang/String;)V",
        ACC_PUBLIC,
        |vm, _, args| {
            let child = string_arg(vm, args[2])?;
            let path = if ref_arg(args, 1).is_null() {
                child
            } else {
                let parent = file_path(vm, ref_arg(args, 1));
                resolve_paths(&parent, &child)
            };
            file_init_path(vm, receiver(args), path)
        },
    ),
    method("<init>", "(Ljava/net/URI;)V", ACC_PUBLIC, |vm, _, args| {
        let uri = ref_arg(args, 1);
        if uri.is_null() {
            return Err(vm.throw_new("java/lang/NullPointerException", None));
        }
        let (class, method) = vm.resolve_virtual_method(uri, "getPath", "()Ljava/lang/String;")?;
        let path = vm
            .invoke_method(class, method, vec![Value::Ref(uri)])?
            .as_ref();
        let text = vm.string_or_empty(path);
        file_init_path(vm, receiver(args), text)
    }),
    method(
        "getName",
        "()Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = file_path(vm, receiver(args));
            object(vm.make_string(&name_of(&path))?)
        },
    ),
    method(
        "getPath",
        "()Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = file_path(vm, receiver(args));
            object(vm.make_string(&path)?)
        },
    ),
    method(
        "getParent",
        "()Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = file_path(vm, receiver(args));
            match parent_of_path(&path) {
                Some(parent) => object(vm.make_string(&parent)?),
                None => object(ObjectRef::NULL),
            }
        },
    ),
    method(
        "getParentFile",
        "()Ljava/io/File;",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = file_path(vm, receiver(args));
            match parent_of_path(&path) {
                Some(parent) => new_file(vm, &parent),
                None => object(ObjectRef::NULL),
            }
        },
    ),
    method(
        "getAbsolutePath",
        "()Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = file_path(vm, receiver(args));
            let absolute = absolute_of_path(vm, &path);
            object(vm.make_string(&absolute)?)
        },
    ),
    method(
        "getAbsoluteFile",
        "()Ljava/io/File;",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = file_path(vm, receiver(args));
            let absolute = absolute_of_path(vm, &path);
            new_file(vm, &absolute)
        },
    ),
    method(
        "getCanonicalPath",
        "()Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = file_path(vm, receiver(args));
            if path.contains('\0') {
                return Err(vm.throw_new("java/io/IOException", Some("Invalid file path")));
            }
            let canonical = canonical_of(vm, &path);
            object(vm.make_string(&canonical)?)
        },
    ),
    method(
        "getCanonicalFile",
        "()Ljava/io/File;",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = file_path(vm, receiver(args));
            if path.contains('\0') {
                return Err(vm.throw_new("java/io/IOException", Some("Invalid file path")));
            }
            let canonical = canonical_of(vm, &path);
            new_file(vm, &canonical)
        },
    ),
    method("exists", "()Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        boolean(fs_metadata(vm, &path).is_some())
    }),
    method("isFile", "()Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        boolean(fs_metadata(vm, &path).is_some_and(|metadata| metadata.kind == FileKind::File))
    }),
    method("isDirectory", "()Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        boolean(fs_metadata(vm, &path).is_some_and(|metadata| metadata.kind == FileKind::Directory))
    }),
    method("isHidden", "()Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        boolean(name_of(&path).starts_with('.'))
    }),
    method("length", "()J", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        long(
            fs_metadata(vm, &path)
                .map(|metadata| metadata.len as i64)
                .unwrap_or(0),
        )
    }),
    method("lastModified", "()J", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        long(
            fs_metadata(vm, &path)
                .map(|metadata| metadata.modified_millis)
                .unwrap_or(0),
        )
    }),
    method("setLastModified", "(J)Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        let millis = long_arg(args, 1);
        if millis < 0 {
            return Err(vm.throw_new("java/lang/IllegalArgumentException", Some("Negative time")));
        }
        let ok = fs_set_modified(vm, &path, millis);
        boolean(ok)
    }),
    method("canRead", "()Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        boolean(
            fs_metadata(vm, &path)
                .is_some_and(|metadata| metadata.mode == 0 || (metadata.mode & 0o400) != 0),
        )
    }),
    method("canWrite", "()Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        boolean(fs_metadata(vm, &path).is_some_and(|metadata| !metadata.readonly))
    }),
    method("canExecute", "()Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        boolean(fs_metadata(vm, &path).is_some())
    }),
    method("createNewFile", "()Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        if path.contains('\0') {
            return Err(vm.throw_new("java/io/IOException", Some("Invalid file path")));
        }
        // The JDK creates the raw path exclusively; an empty path cannot be
        // created and fails with IOException rather than reporting "exists".
        if path.is_empty() {
            return Err(vm.throw_new("java/io/IOException", Some("No such file or directory")));
        }
        if fs_metadata(vm, &path).is_some() {
            return boolean(false);
        }
        if fs_write(vm, &path, &[], false) {
            boolean(true)
        } else {
            Err(vm.throw_new(
                "java/io/IOException",
                Some(&alloc::format!("Cannot create {path}")),
            ))
        }
    }),
    method("mkdir", "()Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        let created = vm
            .host
            .filesystem()
            .map(|fs| fs.create_dir(&path))
            .unwrap_or(false);
        boolean(created)
    }),
    method("mkdirs", "()Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        if fs_metadata(vm, &path).is_some() {
            return boolean(false);
        }
        boolean(fs_create_dir_all(vm, &path))
    }),
    method("delete", "()Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        let Some(metadata) = fs_metadata(vm, &path) else {
            return boolean(false);
        };
        let removed = match metadata.kind {
            FileKind::Directory => fs_remove_dir(vm, &path),
            _ => fs_remove_file(vm, &path),
        };
        boolean(removed)
    }),
    method(
        "renameTo",
        "(Ljava/io/File;)Z",
        ACC_PUBLIC,
        |vm, _, args| {
            let from = file_path(vm, receiver(args));
            if ref_arg(args, 1).is_null() {
                return Err(vm.throw_new("java/lang/NullPointerException", None));
            }
            let to = file_path(vm, ref_arg(args, 1));
            boolean(fs_rename(vm, &from, &to))
        },
    ),
    method(
        "list",
        "()[Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = file_path(vm, receiver(args));
            match fs_list(vm, &path) {
                Some(names) => crate::lang::string_array(vm, &names),
                None => object(ObjectRef::NULL),
            }
        },
    ),
    method(
        "list",
        "(Ljava/io/FilenameFilter;)[Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, args| {
            let filter = ref_arg(args, 1);
            let path = file_path(vm, receiver(args));
            let Some(names) = fs_list(vm, &path) else {
                return object(ObjectRef::NULL);
            };
            let directory = new_file(vm, &path)?;
            let accepted = filter_names(vm, &names, |vm, name| {
                if filter.is_null() {
                    return Ok(true);
                }
                let text = vm.make_string(name)?;
                let (declaring, method) = vm.resolve_virtual_method(
                    filter,
                    "accept",
                    "(Ljava/io/File;Ljava/lang/String;)Z",
                )?;
                Ok(vm
                    .invoke_method(
                        declaring,
                        method,
                        vec![Value::Ref(filter), directory, Value::Ref(text)],
                    )?
                    .as_int()
                    != 0)
            })?;
            crate::lang::string_array(vm, &accepted)
        },
    ),
    method(
        "list",
        "(Ljava/io/FileFilter;)[Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, args| {
            let filter = ref_arg(args, 1);
            let path = file_path(vm, receiver(args));
            let Some(names) = fs_list(vm, &path) else {
                return object(ObjectRef::NULL);
            };
            let accepted = filter_names(vm, &names, |vm, name| {
                if filter.is_null() {
                    return Ok(true);
                }
                let full = join_paths(&path, name);
                let entry = new_file(vm, &full)?;
                let (declaring, method) =
                    vm.resolve_virtual_method(filter, "accept", "(Ljava/io/File;)Z")?;
                Ok(vm
                    .invoke_method(
                        declaring,
                        method,
                        vec![Value::Ref(filter), Value::Ref(entry.as_ref())],
                    )?
                    .as_int()
                    != 0)
            })?;
            crate::lang::string_array(vm, &accepted)
        },
    ),
    method(
        "listRoots",
        "()[Ljava/io/File;",
        ACC_PUBLIC | ACC_STATIC,
        |vm, _, _| {
            // The Unix filesystem has a single root; listRoots returns it as a File.
            file_array(vm, &[String::from("/")])
        },
    ),
    method(
        "listFiles",
        "()[Ljava/io/File;",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = file_path(vm, receiver(args));
            let Some(names) = fs_list(vm, &path) else {
                return object(ObjectRef::NULL);
            };
            let file_class = vm.resolve_class("java/io/File")?;
            let array = vm.allocate_object_array(file_class, names.len())?;
            for (index, name) in names.iter().enumerate() {
                let full = join_paths(&path, name);
                let value = new_file(vm, &full)?;
                vm.array_set_ref(array, index, value.as_ref())?;
            }
            object(array)
        },
    ),
    method(
        "listFiles",
        "(Ljava/io/FilenameFilter;)[Ljava/io/File;",
        ACC_PUBLIC,
        |vm, _, args| {
            let filter = ref_arg(args, 1);
            let path = file_path(vm, receiver(args));
            let Some(names) = fs_list(vm, &path) else {
                return object(ObjectRef::NULL);
            };
            let directory = new_file(vm, &path)?;
            let accepted = filter_names(vm, &names, |vm, name| {
                if filter.is_null() {
                    return Ok(true);
                }
                let text = vm.make_string(name)?;
                let (declaring, method) = vm.resolve_virtual_method(
                    filter,
                    "accept",
                    "(Ljava/io/File;Ljava/lang/String;)Z",
                )?;
                Ok(vm
                    .invoke_method(
                        declaring,
                        method,
                        vec![Value::Ref(filter), directory, Value::Ref(text)],
                    )?
                    .as_int()
                    != 0)
            })?;
            file_array(vm, &accepted_paths(&path, &accepted))
        },
    ),
    method(
        "listFiles",
        "(Ljava/io/FileFilter;)[Ljava/io/File;",
        ACC_PUBLIC,
        |vm, _, args| {
            let filter = ref_arg(args, 1);
            let path = file_path(vm, receiver(args));
            let Some(names) = fs_list(vm, &path) else {
                return object(ObjectRef::NULL);
            };
            let accepted = filter_names(vm, &names, |vm, name| {
                if filter.is_null() {
                    return Ok(true);
                }
                let full = join_paths(&path, name);
                let entry = new_file(vm, &full)?;
                let (declaring, method) =
                    vm.resolve_virtual_method(filter, "accept", "(Ljava/io/File;)Z")?;
                Ok(vm
                    .invoke_method(
                        declaring,
                        method,
                        vec![Value::Ref(filter), Value::Ref(entry.as_ref())],
                    )?
                    .as_int()
                    != 0)
            })?;
            file_array(vm, &accepted_paths(&path, &accepted))
        },
    ),
    method(
        "toString",
        "()Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = file_path(vm, receiver(args));
            object(vm.make_string(&path)?)
        },
    ),
    method(
        "equals",
        "(Ljava/lang/Object;)Z",
        ACC_PUBLIC,
        |vm, _, args| {
            let other = ref_arg(args, 1);
            if other.is_null() || vm.class_of(other) != vm.class_of(receiver(args)) {
                return boolean(false);
            }
            boolean(file_path(vm, receiver(args)) == file_path(vm, other))
        },
    ),
    method("hashCode", "()I", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        let mut hash = 0i32;
        for unit in path.encode_utf16() {
            hash = hash.wrapping_mul(31).wrapping_add(i32::from(unit));
        }
        int(hash)
    }),
    method(
        "compareTo",
        "(Ljava/io/File;)I",
        ACC_PUBLIC,
        |vm, _, args| {
            let a = file_path(vm, receiver(args));
            if ref_arg(args, 1).is_null() {
                return Err(vm.throw_new("java/lang/NullPointerException", None));
            }
            let b = file_path(vm, ref_arg(args, 1));
            int(match a.cmp(&b) {
                core::cmp::Ordering::Less => -1,
                core::cmp::Ordering::Equal => 0,
                core::cmp::Ordering::Greater => 1,
            })
        },
    ),
    method("isAbsolute", "()Z", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        boolean(path.starts_with('/'))
    }),
    method(
        "createTempFile",
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/io/File;",
        ACC_PUBLIC | ACC_STATIC,
        |vm, _, args| file_create_temp_file(vm, args),
    ),
    method(
        "createTempFile",
        "(Ljava/lang/String;Ljava/lang/String;Ljava/io/File;)Ljava/io/File;",
        ACC_PUBLIC | ACC_STATIC,
        |vm, _, args| file_create_temp_file(vm, args),
    ),
    method("deleteOnExit", "()V", ACC_PUBLIC, |vm, _, args| {
        // Register the resolved absolute path; the launcher deletes registered
        // paths in reverse (LIFO) order when the VM finishes, mirroring
        // java.io.File.DeleteOnExitHook (a directory is removed after its contents).
        let path = file_path(vm, receiver(args));
        let path = fs_resolve(vm, &path);
        if !vm.delete_on_exit.iter().any(|p| p == &path) {
            vm.delete_on_exit.push(path);
        }
        void()
    }),
    method("setReadOnly", "()Z", ACC_PUBLIC, |vm, _, args| {
        let this = receiver(args);
        let path = file_path(vm, this);
        let path = fs_resolve(vm, &path);
        let Some(fs) = vm.host.filesystem() else {
            return boolean(false);
        };
        let Some(meta) = fs.metadata(&path) else {
            return boolean(false);
        };
        boolean(fs.set_mode(&path, meta.mode & !0o222))
    }),
    method("toURL", "()Ljava/net/URL;", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        if path.contains('\0') {
            return Err(vm.throw_new("java/net/MalformedURLException", Some("Invalid file path")));
        }
        let absolute = absolute_of_path(vm, &path);
        let is_dir = vm
            .host
            .filesystem()
            .and_then(|fs| fs.metadata(&absolute))
            .map(|m| m.kind == FileKind::Directory)
            .unwrap_or(false);
        let suffix = if is_dir && !absolute.ends_with('/') {
            "/"
        } else {
            ""
        };
        let text = alloc::format!("file:{absolute}{suffix}");
        object(crate::net::new_url(vm, &text)?)
    }),
    method("toURI", "()Ljava/net/URI;", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, receiver(args));
        let absolute = absolute_of_path(vm, &path);
        let is_dir = vm
            .host
            .filesystem()
            .and_then(|fs| fs.metadata(&absolute))
            .map(|m| m.kind == FileKind::Directory)
            .unwrap_or(false);
        let suffix = if is_dir && !absolute.ends_with('/') {
            "/"
        } else {
            ""
        };
        let encoded = uri_encode_path(&absolute);
        let text = alloc::format!("file:{encoded}{suffix}");
        crate::uri::new_uri(vm, &text)
    }),
    method(
        "toPath",
        "()Ljava/nio/file/Path;",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = file_path(vm, receiver(args));
            if path.contains('\0') {
                let class = vm.resolve_class("java/nio/file/InvalidPathException")?;
                let (ctor_class, ctor) = vm
                    .find_method(class, "<init>", "(Ljava/lang/String;Ljava/lang/String;)V")
                    .ok_or_else(|| {
                        VmError::internal("InvalidPathException lacks its constructor")
                    })?;
                let instance = vm.new_instance(class)?;
                let input = vm.make_string(&path)?;
                let reason = vm.make_string("Invalid file path")?;
                vm.invoke_method(
                    ctor_class,
                    ctor,
                    vec![Value::Ref(instance), Value::Ref(input), Value::Ref(reason)],
                )?;
                return Err(VmError::Thrown(instance));
            }
            crate::nio::new_path(vm, &path)
        },
    ),
    method("setReadable", "(Z)Z", ACC_PUBLIC, |vm, _, args| {
        file_set_access(vm, receiver(args), 0o400, crate::bool_arg(args, 1), true)
    }),
    method("setReadable", "(ZZ)Z", ACC_PUBLIC, |vm, _, args| {
        file_set_access(
            vm,
            receiver(args),
            0o400,
            crate::bool_arg(args, 1),
            crate::bool_arg(args, 2),
        )
    }),
    method("setWritable", "(Z)Z", ACC_PUBLIC, |vm, _, args| {
        file_set_access(vm, receiver(args), 0o200, crate::bool_arg(args, 1), true)
    }),
    method("setWritable", "(ZZ)Z", ACC_PUBLIC, |vm, _, args| {
        file_set_access(
            vm,
            receiver(args),
            0o200,
            crate::bool_arg(args, 1),
            crate::bool_arg(args, 2),
        )
    }),
    method("setExecutable", "(Z)Z", ACC_PUBLIC, |vm, _, args| {
        file_set_access(vm, receiver(args), 0o100, crate::bool_arg(args, 1), true)
    }),
    method("setExecutable", "(ZZ)Z", ACC_PUBLIC, |vm, _, args| {
        file_set_access(
            vm,
            receiver(args),
            0o100,
            crate::bool_arg(args, 1),
            crate::bool_arg(args, 2),
        )
    }),
    method("getTotalSpace", "()J", ACC_PUBLIC, |vm, _, args| {
        file_space(vm, receiver(args), 0)
    }),
    method("getFreeSpace", "()J", ACC_PUBLIC, |vm, _, args| {
        file_space(vm, receiver(args), 1)
    }),
    method("getUsableSpace", "()J", ACC_PUBLIC, |vm, _, args| {
        file_space(vm, receiver(args), 2)
    }),
];

pub(crate) const FILE: oxjvm_vm::NativeClass = class(
    "java/io/File",
    Some("java/lang/Object"),
    &["java/io/Serializable", "java/lang/Comparable"],
    ACC_PUBLIC,
    &[
        field("path", "Ljava/lang/String;", ACC_PRIVATE, None),
        field(
            "separator",
            "Ljava/lang/String;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
        field(
            "separatorChar",
            "C",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
        field(
            "pathSeparator",
            "Ljava/lang/String;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
        field(
            "pathSeparatorChar",
            "C",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
    ],
    &FILE_METHODS,
    Some(file_clinit),
);

fn file_clinit(vm: &mut Vm<'_>) -> Result<(), VmError> {
    let class = vm.resolve_class("java/io/File")?;
    let separator =
        crate::lang::system_property(vm, "file.separator").unwrap_or_else(|| "/".into());
    let separator = vm.make_string(&separator)?;
    vm.set_static_value(
        class,
        "separator",
        "Ljava/lang/String;",
        Value::Ref(separator),
    );
    let path_separator =
        crate::lang::system_property(vm, "path.separator").unwrap_or_else(|| ":".into());
    let path_separator = vm.make_string(&path_separator)?;
    vm.set_static_value(
        class,
        "pathSeparator",
        "Ljava/lang/String;",
        Value::Ref(path_separator),
    );
    vm.set_static_value(class, "separatorChar", "C", Value::Int('/' as i32));
    vm.set_static_value(class, "pathSeparatorChar", "C", Value::Int(':' as i32));
    Ok(())
}

/// Percent-encode a file path for the path component of a `file:` URI, the way
/// `new URI("file", null, path, null)` quotes characters outside the URI set.
pub(crate) fn uri_encode_path(path: &str) -> String {
    let mut out = String::new();
    for &byte in path.as_bytes() {
        let allowed = byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'.'
                    | b'_'
                    | b'~'
                    | b'!'
                    | b'$'
                    | b'&'
                    | b'\''
                    | b'('
                    | b')'
                    | b'*'
                    | b'+'
                    | b','
                    | b';'
                    | b'='
                    | b':'
                    | b'@'
                    | b'/'
            );
        if allowed {
            out.push(byte as char);
        } else {
            out.push_str(&alloc::format!("%{byte:02X}"));
        }
    }
    out
}

pub(crate) fn file_path(vm: &Vm<'_>, this: ObjectRef) -> String {
    let class = vm.class_of(this);
    vm.read_string_field(this, class, "path")
        .unwrap_or_default()
}

/// Adjust one permission bit group (`0o400` read, `0o200` write, `0o100` exec).
fn file_set_access(
    vm: &mut Vm<'_>,
    this: ObjectRef,
    bit: u32,
    enabled: bool,
    owner_only: bool,
) -> Result<Value, VmError> {
    let path = file_path(vm, this);
    let path = fs_resolve(vm, &path);
    let Some(fs) = vm.host.filesystem() else {
        return boolean(false);
    };
    let Some(meta) = fs.metadata(&path) else {
        return boolean(false);
    };
    let mask = if owner_only {
        bit
    } else {
        bit | (bit >> 3) | (bit >> 6)
    };
    let mode = if enabled {
        meta.mode | mask
    } else {
        meta.mode & !mask
    };
    boolean(fs.set_mode(&path, mode))
}

/// One of `(total, free, usable)` bytes for the filesystem holding the file.
fn file_space(vm: &mut Vm<'_>, this: ObjectRef, index: usize) -> Result<Value, VmError> {
    let path = file_path(vm, this);
    let path = fs_resolve(vm, &path);
    let value = vm
        .host
        .filesystem()
        .and_then(|fs| fs.disk_space(&path))
        .map(|space| match index {
            0 => space.0,
            1 => space.1,
            _ => space.2,
        })
        .unwrap_or(0);
    long(value as i64)
}

fn file_init_path(vm: &mut Vm<'_>, this: ObjectRef, path: String) -> Result<Value, VmError> {
    let class = vm.class_of(this);
    let (declaring, field) = vm.find_field(class, "path", "Ljava/lang/String;")?;
    let text = vm.make_string(&normalize_path(&path))?;
    vm.set_instance_ref(this, declaring, field, text);
    void()
}

/// Unix path normalization: collapse repeated separators and drop trailing ones, keeping the
/// root `/` and the empty path intact. Dots are left alone, as `UnixFileSystem.normalize` does.
pub(crate) fn normalize_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut prev_slash = false;
    for ch in path.chars() {
        if ch == '/' {
            if !prev_slash {
                out.push(ch);
            }
            prev_slash = true;
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    while out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

/// `File(parent, child)` resolution: an empty (but non-null) parent means the root directory.
fn resolve_paths(parent: &str, child: &str) -> String {
    if parent.is_empty() {
        return alloc::format!("/{child}");
    }
    join_paths(parent, child)
}

pub(crate) fn new_file(vm: &mut Vm<'_>, path: &str) -> Result<Value, VmError> {
    let class = vm.resolve_class("java/io/File")?;
    let instance = vm.new_instance(class)?;
    let (declaring, ctor) = vm
        .find_method(class, "<init>", "(Ljava/lang/String;)V")
        .ok_or_else(|| VmError::internal("File lacks its constructor"))?;
    let text = vm.make_string(path)?;
    vm.invoke_method(
        declaring,
        ctor,
        vec![Value::Ref(instance), Value::Ref(text)],
    )?;
    object(instance)
}

fn join_paths(parent: &str, child: &str) -> String {
    if parent.is_empty() {
        return child.to_string();
    }
    if child.is_empty() {
        return parent.to_string();
    }
    if parent.ends_with('/') {
        alloc::format!("{parent}{child}")
    } else {
        alloc::format!("{parent}/{child}")
    }
}

/// The entries a listing filter accepts, as full paths.
fn filter_names(
    vm: &mut Vm<'_>,
    names: &[String],
    mut accept: impl FnMut(&mut Vm<'_>, &str) -> Result<bool, VmError>,
) -> Result<Vec<String>, VmError> {
    let mut accepted = Vec::new();
    for name in names {
        if accept(vm, name)? {
            accepted.push(name.clone());
        }
    }
    Ok(accepted)
}

/// The accepted names below `path` as full paths.
fn accepted_paths(path: &str, names: &[String]) -> Vec<String> {
    names.iter().map(|name| join_paths(path, name)).collect()
}

/// An array of `File` objects for the given paths.
fn file_array(vm: &mut Vm<'_>, paths: &[String]) -> Result<Value, VmError> {
    let file_class = vm.resolve_class("java/io/File")?;
    let array = vm.allocate_object_array(file_class, paths.len())?;
    for (index, path) in paths.iter().enumerate() {
        let value = new_file(vm, path)?;
        vm.array_set_ref(array, index, value.as_ref())?;
    }
    object(array)
}

pub(crate) fn parent_of_path(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.rfind('/') {
        Some(0) => Some("/".to_string()),
        Some(index) => Some(trimmed[..index].to_string()),
        None => None,
    }
}

fn name_of(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        Some(index) => trimmed[index + 1..].to_string(),
        None => trimmed.to_string(),
    }
}

pub(crate) fn absolute_of_path(vm: &mut Vm<'_>, path: &str) -> String {
    if path.starts_with('/') {
        return path.to_string();
    }
    // The JDK captures user.dir once at file-system initialization; resolve
    // against that snapshot, not the live property (bug 8194154).
    let cwd = match vm.file_user_dir.clone() {
        Some(dir) => dir,
        None => {
            let dir = crate::lang::system_property(vm, "user.dir").unwrap_or_else(|| "/".into());
            vm.file_user_dir = Some(dir.clone());
            dir
        }
    };
    let cwd = cwd.trim_end_matches('/');
    if path.is_empty() {
        if cwd.is_empty() {
            String::from("/")
        } else {
            cwd.to_string()
        }
    } else if cwd.is_empty() {
        alloc::format!("/{path}")
    } else {
        alloc::format!("{cwd}/{path}")
    }
}

fn canonical_of(vm: &mut Vm<'_>, path: &str) -> String {
    let absolute = absolute_of_path(vm, path);
    match vm
        .host
        .filesystem()
        .and_then(|fs| fs.canonicalize(&absolute))
    {
        Some(canonical) => canonical,
        // The path does not exist on the host file system; the JDK still
        // normalizes `.` and `..` lexically, clamping `..` at the root.
        None => normalize_absolute(&absolute),
    }
}

/// Lexically normalize an absolute path: drop empty and `.` components and
/// resolve `..`, clamping at the root (Unix semantics).
fn normalize_absolute(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for comp in path.split('/') {
        match comp {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            c => parts.push(c),
        }
    }
    alloc::format!("/{}", parts.join("/"))
}

/// The JDK treats `new File("")` as the current directory for filesystem
/// operations. Resolve only the empty path so that non-empty relative and
/// absolute paths keep their existing handling.
pub(crate) fn fs_resolve(vm: &mut Vm<'_>, path: &str) -> String {
    if path.is_empty() {
        absolute_of_path(vm, path)
    } else {
        path.to_string()
    }
}

fn fs_metadata(vm: &mut Vm<'_>, path: &str) -> Option<FileMetadata> {
    let path = fs_resolve(vm, path);
    vm.host.filesystem()?.metadata(&path)
}

fn fs_list(vm: &mut Vm<'_>, path: &str) -> Option<Vec<String>> {
    let path = fs_resolve(vm, path);
    vm.host.filesystem()?.list(&path)
}

fn fs_write(vm: &mut Vm<'_>, path: &str, bytes: &[u8], append: bool) -> bool {
    let path = fs_resolve(vm, path);
    vm.host
        .filesystem()
        .map(|fs| fs.write(&path, bytes, append))
        .unwrap_or(false)
}

fn fs_create_dir_all(vm: &mut Vm<'_>, path: &str) -> bool {
    let path = fs_resolve(vm, path);
    vm.host
        .filesystem()
        .map(|fs| fs.create_dir_all(&path))
        .unwrap_or(false)
}

fn fs_remove_file(vm: &mut Vm<'_>, path: &str) -> bool {
    let path = fs_resolve(vm, path);
    vm.host
        .filesystem()
        .map(|fs| fs.remove_file(&path))
        .unwrap_or(false)
}

fn fs_remove_dir(vm: &mut Vm<'_>, path: &str) -> bool {
    let path = fs_resolve(vm, path);
    vm.host
        .filesystem()
        .map(|fs| fs.remove_dir(&path))
        .unwrap_or(false)
}

fn fs_rename(vm: &mut Vm<'_>, from: &str, to: &str) -> bool {
    let from = fs_resolve(vm, from);
    let to = fs_resolve(vm, to);
    vm.host
        .filesystem()
        .map(|fs| fs.rename(&from, &to))
        .unwrap_or(false)
}

fn fs_set_modified(vm: &mut Vm<'_>, path: &str, millis: i64) -> bool {
    let path = fs_resolve(vm, path);
    vm.host
        .filesystem()
        .map(|fs| fs.set_modified(&path, millis))
        .unwrap_or(false)
}

// -------------------------------------------------------------------------------------------
// java.io.FileInputStream
// -------------------------------------------------------------------------------------------

const FILE_INPUT_STREAM_METHODS: [oxjvm_vm::NativeMethodDef; 11] = [
    method(
        "<init>",
        "(Ljava/lang/String;)V",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = string_arg(vm, args[1])?;
            file_input_init(vm, receiver(args), &path)
        },
    ),
    method("<init>", "(Ljava/io/File;)V", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, ref_arg(args, 1));
        file_input_init(vm, receiver(args), &path)
    }),
    method("read", "()I", ACC_PUBLIC, file_input_read),
    method("read", "([B)I", ACC_PUBLIC, |vm, _, args| {
        let target = ref_arg(args, 1);
        let length = vm.array_length(target).unwrap_or(0) as i32;
        file_input_read_into(vm, receiver(args), target, 0, length)
    }),
    method("read", "([BII)I", ACC_PUBLIC, |vm, _, args| {
        let target = ref_arg(args, 1);
        let offset = crate::int_arg(args, 2);
        let count = crate::int_arg(args, 3);
        file_input_read_into(vm, receiver(args), target, offset, count)
    }),
    method("available", "()I", ACC_PUBLIC, |vm, _, args| {
        let this = receiver(args);
        let (length, position) = file_input_state(vm, this)?;
        int((length as i32 - position as i32).max(0))
    }),
    method("close", "()V", ACC_PUBLIC, |vm, _, args| {
        write_z_field(vm, receiver(args), "closed", true);
        void()
    }),
    method("skip", "(J)J", ACC_PUBLIC, |vm, _, args| {
        let this = receiver(args);
        let (_, position) = file_input_state(vm, this)?;
        let requested = long_arg(args, 1);
        // The JDK seeks by the signed delta clamped at zero; skipping past
        // EOF is allowed and available() reports zero there.
        let next = (position as i64).saturating_add(requested).max(0) as usize;
        let next = next.min(i32::MAX as usize);
        write_file_position(vm, this, next);
        long(next as i64 - position as i64)
    }),
    method(
        "transferTo",
        "(Ljava/io/OutputStream;)J",
        ACC_PUBLIC,
        |vm, _, args| {
            // The JDK copies what is left in 8 KiB chunks and reports the number of bytes.
            let this = receiver(args);
            let target = ref_arg(args, 1);
            if target.is_null() {
                return Err(vm.throw_new("java/lang/NullPointerException", Some("out")));
            }
            let class = vm.class_of(this);
            let data = vm
                .read_ref_field(this, class, "data", "[B")
                .unwrap_or(ObjectRef::NULL);
            let (length, position) = file_input_state(vm, this)?;
            let mut transferred = 0i64;
            let mut offset = position;
            while offset < length {
                let count = 8192usize.min(length - offset);
                let (declaring, method) = vm.resolve_virtual_method(target, "write", "([BII)V")?;
                vm.invoke_method(
                    declaring,
                    method,
                    vec![
                        Value::Ref(target),
                        Value::Ref(data),
                        Value::Int(offset as i32),
                        Value::Int(count as i32),
                    ],
                )?;
                offset += count;
                transferred += count as i64;
            }
            write_file_position(vm, this, offset);
            long(transferred)
        },
    ),
    method(
        "getChannel",
        "()Ljava/nio/channels/FileChannel;",
        ACC_PUBLIC,
        |vm, _, args| {
            let this = receiver(args);
            let path = vm
                .read_string_field(this, vm.class_of(this), "path")
                .unwrap_or_default();
            // getChannel still hands out a channel after the stream is closed;
            // the channel is simply closed too (JDK behavior).
            let closed = read_z_field(vm, this, "closed");
            let position = crate::lang::read_int_field(vm, this, "position").max(0);
            let channel = crate::nio::new_file_channel(vm, &path, position as i64, false)?;
            if closed {
                crate::lang::write_int_field(vm, channel, "open", 0);
            }
            crate::nio::set_file_channel_owner(vm, channel, this)?;
            object(channel)
        },
    ),
    method(
        "getFD",
        "()Ljava/io/FileDescriptor;",
        ACC_PUBLIC,
        |vm, _, _| {
            let class = vm.resolve_class("java/io/FileDescriptor")?;
            object(vm.new_instance(class)?)
        },
    ),
];

pub(crate) const FILE_INPUT_STREAM: oxjvm_vm::NativeClass = class(
    "java/io/FileInputStream",
    Some("java/io/InputStream"),
    &[],
    ACC_PUBLIC,
    &[
        field("path", "Ljava/lang/String;", ACC_PRIVATE, None),
        field("data", "[B", ACC_PRIVATE, None),
        field("position", "I", ACC_PRIVATE, None),
        field("closed", "Z", ACC_PRIVATE, None),
    ],
    &FILE_INPUT_STREAM_METHODS,
    None,
);

fn file_input_init(vm: &mut Vm<'_>, this: ObjectRef, path: &str) -> Result<Value, VmError> {
    if path.contains('\0') {
        return Err(vm.throw_new("java/io/FileNotFoundException", Some("Invalid file path")));
    }
    let path = normalize_path(path);
    let Some(bytes) = vm.host.filesystem().and_then(|fs| fs.read(&path)) else {
        return Err(vm.throw_new("java/io/FileNotFoundException", Some(&path)));
    };
    let class = vm.class_of(this);
    let (declaring, field) = vm.find_field(class, "path", "Ljava/lang/String;")?;
    let text = vm.make_string(&path)?;
    vm.set_instance_ref(this, declaring, field, text);
    let data = vm.allocate_array_of(ArrayComponent::Byte, bytes.len())?;
    for (index, byte) in bytes.iter().enumerate() {
        vm.array_set(
            data,
            index as i32,
            Value::Int(i32::from(*byte as i8)),
            false,
        )?;
    }
    let (declaring, field) = vm.find_field(class, "data", "[B")?;
    vm.set_instance_ref(this, declaring, field, data);
    crate::lang::write_int_field(vm, this, "position", 0);
    void()
}

fn file_input_state(vm: &mut Vm<'_>, this: ObjectRef) -> Result<(usize, usize), VmError> {
    if read_z_field(vm, this, "closed") {
        return Err(vm.throw_new("java/io/IOException", Some("Stream closed")));
    }
    let class = vm.class_of(this);
    let data = vm
        .read_ref_field(this, class, "data", "[B")
        .unwrap_or(ObjectRef::NULL);
    let mut length = vm.array_length(data).unwrap_or(0);
    let position = crate::lang::read_int_field(vm, this, "position").max(0) as usize;
    // The JDK reads through the live descriptor, so bytes appended after the
    // stream was opened become visible; refresh the cached snapshot at EOF.
    if position >= length {
        let path = vm
            .read_string_field(this, class, "path")
            .unwrap_or_default();
        if let Some(bytes) = vm.host.filesystem().and_then(|fs| fs.read(&path)) {
            if bytes.len() > length {
                let data = vm.allocate_array_of(ArrayComponent::Byte, bytes.len())?;
                for (index, byte) in bytes.iter().enumerate() {
                    vm.array_set(
                        data,
                        index as i32,
                        Value::Int(i32::from(*byte as i8)),
                        false,
                    )?;
                }
                let (declaring, field) = vm.find_field(class, "data", "[B")?;
                vm.set_instance_ref(this, declaring, field, data);
                length = bytes.len();
            }
        }
    }
    Ok((length, position))
}

fn write_file_position(vm: &mut Vm<'_>, this: ObjectRef, position: usize) {
    let class = vm.class_of(this);
    if let Some((declaring, field)) = vm.find_field_opt(class, "position", "I") {
        vm.set_instance_int(this, declaring, field, position as i32);
    }
}

/// Shorten a name component by `excess`, but never below `min` (JDK `shortenSubName`).
fn shorten_sub_name(length: usize, excess: usize, min: usize) -> usize {
    let shortened = length.saturating_sub(excess).max(min);
    shortened.min(length)
}

fn file_create_temp_file(vm: &mut Vm<'_>, args: &[Value]) -> Result<Value, VmError> {
    let prefix = string_arg(vm, args[0])?;
    if prefix.chars().count() < 3 {
        let message =
            alloc::format!("Prefix string \"{prefix}\" too short: length must be at least 3");
        return Err(vm.throw_new("java/lang/IllegalArgumentException", Some(&message)));
    }
    let suffix = match args.get(1).copied() {
        Some(Value::Ref(reference)) if !reference.is_null() => vm.string_or_empty(reference),
        _ => String::from(".tmp"),
    };
    let dir = match args.get(2).copied() {
        Some(Value::Ref(reference)) if !reference.is_null() => file_path(vm, reference),
        _ => crate::lang::system_property(vm, "java.io.tmpdir").unwrap_or_else(|| "/tmp".into()),
    };
    if dir.contains('\0') {
        return Err(vm.throw_new(
            "java/io/IOException",
            Some("Unable to create temporary file"),
        ));
    }
    // Only the file name of the prefix is used, as `new File(prefix).getName()`.
    let prefix = name_of(&normalize_path(&prefix));
    let prefix_chars: Vec<char> = prefix.chars().collect();
    let suffix_chars: Vec<char> = suffix.chars().collect();
    let name_max = 255usize;
    loop {
        let seed = vm.host.random_seed();
        let nus = alloc::format!("{seed}");
        let nus_chars: Vec<char> = nus.chars().collect();
        let mut prefix_len = prefix_chars.len();
        let mut nus_len = nus_chars.len();
        let mut suffix_len = suffix_chars.len();
        let total = prefix_len + nus_len + suffix_len;
        if total > name_max {
            let mut excess = total - name_max;
            prefix_len = shorten_sub_name(prefix_len, excess, 3);
            excess = prefix_len + nus_len + suffix_len - name_max;
            if excess > 0 {
                let min = if suffix.starts_with('.') { 4 } else { 0 };
                suffix_len = shorten_sub_name(suffix_len, excess, min);
                suffix_len = shorten_sub_name(suffix_len, excess, 3);
                excess = prefix_len + nus_len + suffix_len - name_max;
            }
            if excess > 0 && excess + 5 <= nus_len {
                nus_len = shorten_sub_name(nus_len, excess, 5);
            }
        }
        let mut name: String = prefix_chars[..prefix_len].iter().collect();
        name.extend(nus_chars[..nus_len].iter());
        name.extend(suffix_chars[..suffix_len].iter());
        let name = normalize_path(&name);
        if name.contains('\0') || name != name_of(&name) {
            let message = alloc::format!("Unable to create temporary file, {name}");
            return Err(vm.throw_new("java/io/IOException", Some(&message)));
        }
        let path = join_paths(&dir, &name);
        if fs_metadata(vm, &path).is_some() {
            continue;
        }
        let created = vm
            .host
            .filesystem()
            .map(|fs| fs.write(&path, &[], false))
            .unwrap_or(false);
        if !created {
            return Err(vm.throw_new(
                "java/io/IOException",
                Some("Unable to create temporary file"),
            ));
        }
        return new_file(vm, &path);
    }
}

fn file_input_read(
    vm: &mut Vm<'_>,
    _c: oxjvm_vm::NativeContext,
    args: &[Value],
) -> Result<Value, VmError> {
    let this = receiver(args);
    let (length, position) = file_input_state(vm, this)?;
    if position >= length {
        return int(-1);
    }
    let class = vm.class_of(this);
    let data = vm
        .read_ref_field(this, class, "data", "[B")
        .unwrap_or(ObjectRef::NULL);
    let byte = vm.array_get(data, position as i32)?.as_int();
    write_file_position(vm, this, position + 1);
    int(byte & 0xFF)
}

fn file_input_read_into(
    vm: &mut Vm<'_>,
    this: ObjectRef,
    target: ObjectRef,
    offset: i32,
    count: i32,
) -> Result<Value, VmError> {
    if target.is_null() {
        return Err(vm.throw_new("java/lang/NullPointerException", None));
    }
    if offset < 0 || count < 0 {
        return Err(vm.throw_new("java/lang/IndexOutOfBoundsException", None));
    }
    let target_length = vm.array_length(target)? as i32;
    if i64::from(offset) + i64::from(count) > i64::from(target_length) {
        return Err(vm.throw_new("java/lang/IndexOutOfBoundsException", None));
    }
    let (length, position) = file_input_state(vm, this)?;
    if position >= length {
        return int(-1);
    }
    let class = vm.class_of(this);
    let data = vm
        .read_ref_field(this, class, "data", "[B")
        .unwrap_or(ObjectRef::NULL);
    let available = (length - position).min(count as usize) as i32;
    for index in 0..available {
        let byte = vm
            .array_get(data, (position + index as usize) as i32)?
            .as_int();
        vm.array_set(target, offset + index, Value::Int(byte), false)?;
    }
    write_file_position(vm, this, position + available as usize);
    int(available)
}

// -------------------------------------------------------------------------------------------
// java.io.FileOutputStream
// -------------------------------------------------------------------------------------------

const FILE_OUTPUT_STREAM_METHODS: [oxjvm_vm::NativeMethodDef; 12] = [
    method(
        "<init>",
        "(Ljava/lang/String;)V",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = string_arg(vm, args[1])?;
            file_output_init(vm, receiver(args), &path, false)
        },
    ),
    method(
        "<init>",
        "(Ljava/lang/String;Z)V",
        ACC_PUBLIC,
        |vm, _, args| {
            let path = string_arg(vm, args[1])?;
            let append = crate::bool_arg(args, 2);
            file_output_init(vm, receiver(args), &path, append)
        },
    ),
    method("<init>", "(Ljava/io/File;)V", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, ref_arg(args, 1));
        file_output_init(vm, receiver(args), &path, false)
    }),
    method("<init>", "(Ljava/io/File;Z)V", ACC_PUBLIC, |vm, _, args| {
        let path = file_path(vm, ref_arg(args, 1));
        let append = crate::bool_arg(args, 2);
        file_output_init(vm, receiver(args), &path, append)
    }),
    method(
        "<init>",
        "(Ljava/io/FileDescriptor;)V",
        ACC_PUBLIC,
        |vm, _, args| {
            let fd = ref_arg(args, 1);
            if fd.is_null() {
                return Err(vm.throw_new("java/lang/NullPointerException", None));
            }
            let fd_class = vm.class_of(fd);
            let path = vm
                .read_ref_field(fd, fd_class, "path", "Ljava/lang/String;")
                .unwrap_or(ObjectRef::NULL);
            if path.is_null() {
                return Err(vm.throw_new("java/io/IOException", Some("Invalid file descriptor")));
            }
            let path_text = vm.string_or_empty(path);
            let append = read_z_field(vm, fd, "append");
            file_output_init(vm, receiver(args), &path_text, append)
        },
    ),
    method("write", "(I)V", ACC_PUBLIC, |vm, _, args| {
        let byte = crate::int_arg(args, 1) as u8;
        file_output_write(vm, receiver(args), &[byte])
    }),
    method("write", "([B)V", ACC_PUBLIC, |vm, _, args| {
        let bytes = crate::lang::array_bytes(vm, ref_arg(args, 1))?;
        file_output_write(vm, receiver(args), &bytes)
    }),
    method("write", "([BII)V", ACC_PUBLIC, |vm, _, args| {
        let bytes = crate::lang::array_bytes(vm, ref_arg(args, 1))?;
        let offset = crate::int_arg(args, 2);
        let count = crate::int_arg(args, 3);
        if offset < 0 || count < 0 || (offset + count) as usize > bytes.len() {
            return Err(vm.throw_new("java/lang/IndexOutOfBoundsException", None));
        }
        let slice = bytes[offset as usize..(offset + count) as usize].to_vec();
        file_output_write(vm, receiver(args), &slice)
    }),
    method("flush", "()V", ACC_PUBLIC, |_, _, _| void()),
    method("close", "()V", ACC_PUBLIC, |vm, _, args| {
        write_z_field(vm, receiver(args), "closed", true);
        void()
    }),
    method(
        "getChannel",
        "()Ljava/nio/channels/FileChannel;",
        ACC_PUBLIC,
        |vm, _, args| {
            let this = receiver(args);
            let path = vm
                .read_string_field(this, vm.class_of(this), "path")
                .unwrap_or_default();
            let position = fs_metadata(vm, &path).map_or(0, |metadata| metadata.len as i64);
            let channel = crate::nio::new_file_channel(vm, &path, position, true)?;
            crate::lang::write_int_field(vm, channel, "readable", 0);
            if read_z_field(vm, this, "closed") {
                crate::lang::write_int_field(vm, channel, "open", 0);
            }
            object(channel)
        },
    ),
    method(
        "getFD",
        "()Ljava/io/FileDescriptor;",
        ACC_PUBLIC,
        |vm, _, args| {
            let this = receiver(args);
            let class = vm.resolve_class("java/io/FileDescriptor")?;
            let fd = vm.new_instance(class)?;
            // The descriptor remembers the stream's path and append mode so a
            // new FileOutputStream(fd) keeps writing to the same place.
            let path = vm
                .read_ref_field(this, vm.class_of(this), "path", "Ljava/lang/String;")
                .unwrap_or(ObjectRef::NULL);
            let (fd_declaring, fd_field) = vm.find_field(class, "path", "Ljava/lang/String;")?;
            vm.set_instance_ref(fd, fd_declaring, fd_field, path);
            write_z_field(vm, fd, "append", read_z_field(vm, this, "append"));
            object(fd)
        },
    ),
];

pub(crate) const FILE_OUTPUT_STREAM: oxjvm_vm::NativeClass = class(
    "java/io/FileOutputStream",
    Some("java/io/OutputStream"),
    &[],
    ACC_PUBLIC,
    &[
        field("path", "Ljava/lang/String;", ACC_PRIVATE, None),
        field("append", "Z", ACC_PRIVATE, None),
        field("opened", "Z", ACC_PRIVATE, None),
        field("closed", "Z", ACC_PRIVATE, None),
    ],
    &FILE_OUTPUT_STREAM_METHODS,
    None,
);

fn file_output_init(
    vm: &mut Vm<'_>,
    this: ObjectRef,
    path: &str,
    append: bool,
) -> Result<Value, VmError> {
    if path.contains('\0') {
        return Err(vm.throw_new("java/io/FileNotFoundException", Some("Invalid file path")));
    }
    let path = normalize_path(path);
    if fs_metadata(vm, &path).is_some_and(|metadata| metadata.kind == FileKind::Directory) {
        return Err(vm.throw_new(
            "java/io/FileNotFoundException",
            Some(&alloc::format!("{path} (Is a directory)")),
        ));
    }
    let class = vm.class_of(this);
    let (declaring, field) = vm.find_field(class, "path", "Ljava/lang/String;")?;
    let text = vm.make_string(&path)?;
    vm.set_instance_ref(this, declaring, field, text);
    write_z_field(vm, this, "append", append);
    write_z_field(vm, this, "opened", false);
    void()
}

fn write_z_field(vm: &mut Vm<'_>, this: ObjectRef, name: &str, value: bool) {
    let class = vm.class_of(this);
    if let Some((declaring, field)) = vm.find_field_opt(class, name, "Z") {
        vm.set_instance_int(this, declaring, field, i32::from(value));
    }
}

fn read_z_field(vm: &Vm<'_>, this: ObjectRef, name: &str) -> bool {
    let class = vm.class_of(this);
    vm.read_instance_int_named(this, class, name, "Z")
        .unwrap_or(0)
        != 0
}

fn file_output_write(vm: &mut Vm<'_>, this: ObjectRef, bytes: &[u8]) -> Result<Value, VmError> {
    if read_z_field(vm, this, "closed") {
        return Err(vm.throw_new("java/io/IOException", Some("Stream closed")));
    }
    let path = file_path(vm, this);
    let append = read_z_field(vm, this, "append") || read_z_field(vm, this, "opened");
    if !fs_write(vm, &path, bytes, append) {
        return Err(vm.throw_new(
            "java/io/IOException",
            Some(&alloc::format!("Cannot write to {path}")),
        ));
    }
    write_z_field(vm, this, "opened", true);
    void()
}
