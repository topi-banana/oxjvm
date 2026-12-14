//! `java.nio.charset`: `Charset` and `StandardCharsets`.
//!
//! Only the charsets exercised by the suites are provided (UTF-8, US-ASCII,
//! ISO-8859-1 and the UTF-16 family); `forName` and the `StandardCharsets`
//! constants share one cache so lookups are identity-stable.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use oxjvm_classfile::flags::*;

use crate::{boolean, class, field, int, method, object, receiver, ref_arg, void};
use oxjvm_vm::{ObjectRef, Value, Vm, VmError};

/// (canonical name, additional normalized aliases)
const CHARSETS: &[(&str, &[&str])] = &[
    ("UTF-8", &["utf8", "unicode11utf8"]),
    (
        "US-ASCII",
        &[
            "ascii",
            "usascii",
            "iso646us",
            "ansix3.41968",
            "cp367",
            "csascii",
            "iso646irv1983",
            "us",
        ],
    ),
    (
        "ISO-8859-1",
        &[
            "iso88591",
            "latin1",
            "l1",
            "819",
            "88591",
            "cp819",
            "ibm819",
            "isoir100",
            "csisolatin1",
        ],
    ),
    ("UTF-16", &["utf16", "unicode"]),
    ("UnicodeBig", &["unicodebig"]),
    ("UnicodeLittle", &["unicodelittle"]),
    (
        "UTF-16BE",
        &["utf16be", "unicodebigunmarked", "xutf16be", "iso10646ucs2"],
    ),
    (
        "UTF-16LE",
        &["utf16le", "unicodelittleunmarked", "xutf16le"],
    ),
];

/// Normalize a charset name the way the JDK does for lookups: case-insensitive,
/// ignoring `-` and `_`.
fn normalize(name: &str) -> String {
    name.chars()
        .filter(|c| *c != '-' && *c != '_')
        .flat_map(char::to_lowercase)
        .collect()
}

/// The canonical name for `name`, or `None` when the charset is unknown.
pub(crate) fn canonical_name(name: &str) -> Option<&'static str> {
    let key = normalize(name);
    for (canonical, aliases) in CHARSETS {
        if normalize(canonical) == key || aliases.contains(&key.as_str()) {
            return Some(canonical);
        }
    }
    None
}

/// Encode `text` with the canonical charset `canonical`.
pub(crate) fn encode(text: &str, canonical: &str) -> Vec<u8> {
    match canonical {
        "US-ASCII" => text
            .chars()
            .map(|c| if c.is_ascii() { c as u8 } else { b'?' })
            .collect(),
        "ISO-8859-1" => text
            .chars()
            .map(|c| if (c as u32) < 0x100 { c as u8 } else { b'?' })
            .collect(),
        "UTF-16" => {
            let mut bytes = alloc::vec![0xFE, 0xFF];
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&unit.to_be_bytes());
            }
            bytes
        }
        "UnicodeBig" => {
            let mut bytes = alloc::vec![0xFE, 0xFF];
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&unit.to_be_bytes());
            }
            bytes
        }
        "UnicodeLittle" => {
            let mut bytes = alloc::vec![0xFF, 0xFE];
            for unit in text.encode_utf16() {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            bytes
        }
        "UTF-16BE" => text.encode_utf16().flat_map(u16::to_be_bytes).collect(),
        "UTF-16LE" => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
        // UTF-8 and anything unknown.
        _ => text.as_bytes().to_vec(),
    }
}

/// Encode UTF-16 `units`: the UTF-16 family keeps every unit verbatim, while
/// the other charsets replace unpaired surrogates with `?` as the JDK does.
pub(crate) fn encode_units(units: &[u16], canonical: &str) -> Vec<u8> {
    match canonical {
        "UTF-16" => {
            let mut bytes = alloc::vec![0xFE, 0xFF];
            for unit in units {
                bytes.extend_from_slice(&unit.to_be_bytes());
            }
            bytes
        }
        "UnicodeBig" => {
            let mut bytes = alloc::vec![0xFE, 0xFF];
            for unit in units {
                bytes.extend_from_slice(&unit.to_be_bytes());
            }
            bytes
        }
        "UnicodeLittle" => {
            let mut bytes = alloc::vec![0xFF, 0xFE];
            for unit in units {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
            bytes
        }
        "UTF-16BE" => units.iter().flat_map(|unit| unit.to_be_bytes()).collect(),
        "UTF-16LE" => units.iter().flat_map(|unit| unit.to_le_bytes()).collect(),
        _ => {
            let mut text = String::new();
            let mut index = 0;
            while index < units.len() {
                let unit = units[index];
                if (0xD800..0xDC00).contains(&unit) {
                    if let Some(&low) = units.get(index + 1) {
                        if (0xDC00..0xE000).contains(&low) {
                            let scalar = 0x1_0000
                                + ((u32::from(unit) - 0xD800) << 10)
                                + (u32::from(low) - 0xDC00);
                            if let Some(ch) = char::from_u32(scalar) {
                                text.push(ch);
                                index += 2;
                                continue;
                            }
                        }
                    }
                    text.push('?');
                    index += 1;
                } else if (0xDC00..0xE000).contains(&unit) {
                    text.push('?');
                    index += 1;
                } else {
                    text.push(char::from_u32(u32::from(unit)).unwrap_or('?'));
                    index += 1;
                }
            }
            encode(&text, canonical)
        }
    }
}

/// Decode `bytes` with the canonical charset `canonical` into UTF-16 units.
pub(crate) fn decode(bytes: &[u8], canonical: &str) -> Vec<u16> {
    match canonical {
        "US-ASCII" | "ISO-8859-1" => bytes.iter().map(|byte| u16::from(*byte)).collect(),
        "UTF-16" => {
            if bytes.len() >= 2 {
                match (bytes[0], bytes[1]) {
                    (0xFE, 0xFF) => return decode(&bytes[2..], "UTF-16BE"),
                    (0xFF, 0xFE) => return decode(&bytes[2..], "UTF-16LE"),
                    _ => {}
                }
            }
            decode(bytes, "UTF-16BE")
        }
        "UTF-16BE" => utf16_units(bytes, u16::from_be_bytes),
        "UTF-16LE" => utf16_units(bytes, u16::from_le_bytes),
        "UnicodeBig" => {
            let body = if bytes.starts_with(&[0xFE, 0xFF]) {
                &bytes[2..]
            } else {
                bytes
            };
            utf16_units(body, u16::from_be_bytes)
        }
        "UnicodeLittle" => {
            let body = if bytes.starts_with(&[0xFF, 0xFE]) {
                &bytes[2..]
            } else {
                bytes
            };
            utf16_units(body, u16::from_le_bytes)
        }
        _ => String::from_utf8_lossy(bytes).encode_utf16().collect(),
    }
}

fn utf16_units(bytes: &[u8], combine: fn([u8; 2]) -> u16) -> Vec<u16> {
    bytes
        .chunks_exact(2)
        .map(|pair| combine([pair[0], pair[1]]))
        .collect()
}

/// The canonical name of a `Charset` object.
pub(crate) fn name_of(vm: &Vm<'_>, charset: ObjectRef) -> String {
    if charset.is_null() {
        return String::new();
    }
    vm.read_string_field(charset, vm.class_of(charset), "name")
        .unwrap_or_default()
}

/// Look up (or create and cache) the `Charset` for `name`.
pub(crate) fn for_name(vm: &mut Vm<'_>, name: &str) -> Result<Option<ObjectRef>, VmError> {
    let Some(canonical) = canonical_name(name) else {
        return Ok(None);
    };
    let charset_class = vm.resolve_class("java/nio/charset/Charset")?;
    let map_class = vm.resolve_class("java/util/HashMap")?;
    let cache = match vm.read_static_ref_if_set(charset_class, "cache", "Ljava/util/HashMap;") {
        Some(cache) => cache,
        None => {
            charset_clinit(vm)?;
            vm.read_static_ref_if_set(charset_class, "cache", "Ljava/util/HashMap;")
                .ok_or_else(|| VmError::internal("Charset cache not initialized"))?
        }
    };
    let key = vm.make_string(canonical)?;
    let (get_class, get) = vm
        .find_method(map_class, "get", "(Ljava/lang/Object;)Ljava/lang/Object;")
        .ok_or_else(|| VmError::internal("HashMap.get missing"))?;
    let existing = vm
        .invoke_method(get_class, get, vec![Value::Ref(cache), Value::Ref(key)])?
        .as_ref();
    if !existing.is_null() {
        return Ok(Some(existing));
    }
    let instance = vm.new_instance(charset_class)?;
    let (declaring, field) = vm.find_field(charset_class, "name", "Ljava/lang/String;")?;
    vm.set_instance_ref(instance, declaring, field, key);
    let (put_class, put) = vm
        .find_method(
            map_class,
            "put",
            "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
        )
        .ok_or_else(|| VmError::internal("HashMap.put missing"))?;
    vm.invoke_method(
        put_class,
        put,
        vec![Value::Ref(cache), Value::Ref(key), Value::Ref(instance)],
    )?;
    Ok(Some(instance))
}

/// Whether `name` is a legal charset name (the JDK's `Charset` name syntax).
fn legal_charset_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphanumeric() {
        return false;
    }
    chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':' | '+'))
}

/// The historical alias names of each canonical charset.
const CHARSET_ALIASES: &[(&str, &[&str])] = &[
    ("UTF-8", &["UTF8", "unicode-1-1-utf-8"]),
    (
        "US-ASCII",
        &[
            "646",
            "ANSI_X3.4-1968",
            "ANSI_X3.4-1986",
            "ASCII",
            "IBM367",
            "ISO646-US",
            "ISO_646.irv:1991",
            "ascii7",
            "cp367",
            "csASCII",
            "iso-ir-6",
            "iso_646.irv:1983",
            "us",
        ],
    ),
    (
        "ISO-8859-1",
        &[
            "819",
            "8859_1",
            "IBM-819",
            "IBM819",
            "ISO8859-1",
            "ISO8859_1",
            "ISO_8859-1",
            "ISO_8859-1:1987",
            "ISO_8859_1",
            "cp819",
            "csISOLatin1",
            "iso-ir-100",
            "l1",
            "latin1",
        ],
    ),
    ("UTF-16", &["UTF_16", "UnicodeBig", "unicode", "utf16"]),
    (
        "UTF-16BE",
        &[
            "ISO-10646-UCS-2",
            "UTF_16BE",
            "UnicodeBigUnmarked",
            "X-UTF-16BE",
        ],
    ),
    (
        "UTF-16LE",
        &["UTF_16LE", "UnicodeLittleUnmarked", "X-UTF-16LE"],
    ),
];

/// Whether every character representable in `other` is also representable in `this`.
fn charset_contains(this: &str, other: &str) -> bool {
    match this {
        "US-ASCII" => other == "US-ASCII",
        "ISO-8859-1" => other == "US-ASCII" || other == "ISO-8859-1",
        _ => true,
    }
}

fn charset_for_name(vm: &mut Vm<'_>, name: &str) -> Result<ObjectRef, VmError> {
    match for_name(vm, name)? {
        Some(charset) => Ok(charset),
        None => Err(vm.throw_new("java/nio/charset/UnsupportedCharsetException", Some(name))),
    }
}

/// Resolve a charset by name with the same syntax validation `Charset.forName`
/// performs. Callers handle a null name per their own contract before calling.
pub(crate) fn require_for_name(vm: &mut Vm<'_>, name: &str) -> Result<ObjectRef, VmError> {
    if !legal_charset_name(name) {
        return Err(vm.throw_new("java/nio/charset/IllegalCharsetNameException", Some(name)));
    }
    charset_for_name(vm, name)
}

fn charset_clinit(vm: &mut Vm<'_>) -> Result<(), VmError> {
    let charset_class = vm.resolve_class("java/nio/charset/Charset")?;
    let map_class = vm.resolve_class("java/util/HashMap")?;
    let cache = vm.new_instance(map_class)?;
    let (declaring, ctor) = vm
        .find_method(map_class, "<init>", "()V")
        .ok_or_else(|| VmError::internal("HashMap() missing"))?;
    vm.invoke_method(declaring, ctor, vec![Value::Ref(cache)])?;
    vm.set_static_value(
        charset_class,
        "cache",
        "Ljava/util/HashMap;",
        Value::Ref(cache),
    );
    Ok(())
}

const CHARSET_METHODS: [oxjvm_vm::NativeMethodDef; 18] = [
    method(
        "forName",
        "(Ljava/lang/String;)Ljava/nio/charset/Charset;",
        ACC_PUBLIC | ACC_STATIC,
        |vm, _, args| {
            let reference = args[0].as_ref();
            let name = if reference.is_null() {
                None
            } else {
                vm.string_value(reference)
            };
            let Some(name) = name else {
                return Err(vm.throw_new(
                    "java/lang/IllegalArgumentException",
                    Some("Null charset name"),
                ));
            };
            if !legal_charset_name(&name) {
                return Err(
                    vm.throw_new("java/nio/charset/IllegalCharsetNameException", Some(&name))
                );
            }
            object(charset_for_name(vm, &name)?)
        },
    ),
    method(
        "isSupported",
        "(Ljava/lang/String;)Z",
        ACC_PUBLIC | ACC_STATIC,
        |vm, _, args| {
            let name = match args[0] {
                Value::Ref(reference) => vm.string_value(reference),
                _ => None,
            };
            boolean(name.is_some_and(|name| canonical_name(&name).is_some()))
        },
    ),
    method(
        "defaultCharset",
        "()Ljava/nio/charset/Charset;",
        ACC_PUBLIC | ACC_STATIC,
        |vm, _, _| object(charset_for_name(vm, "UTF-8")?),
    ),
    method(
        "availableCharsets",
        "()Ljava/util/SortedMap;",
        ACC_PUBLIC | ACC_STATIC,
        |vm, _, _| {
            let map_class = vm.resolve_class("java/util/HashMap")?;
            let map = vm.new_instance(map_class)?;
            let (declaring, ctor) = vm
                .find_method(map_class, "<init>", "()V")
                .ok_or_else(|| VmError::internal("HashMap() missing"))?;
            vm.invoke_method(declaring, ctor, vec![Value::Ref(map)])?;
            let (put_class, put) = vm
                .find_method(
                    map_class,
                    "put",
                    "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;",
                )
                .ok_or_else(|| VmError::internal("HashMap.put missing"))?;
            for (canonical, _) in CHARSETS {
                let key = vm.make_string(canonical)?;
                let value = charset_for_name(vm, canonical)?;
                vm.invoke_method(
                    put_class,
                    put,
                    vec![Value::Ref(map), Value::Ref(key), Value::Ref(value)],
                )?;
            }
            object(map)
        },
    ),
    method("name", "()Ljava/lang/String;", ACC_PUBLIC, |vm, _, args| {
        let name = name_of(vm, receiver(args));
        object(vm.make_string(&name)?)
    }),
    method(
        "compareTo",
        "(Ljava/nio/charset/Charset;)I",
        ACC_PUBLIC,
        |vm, _, args| {
            let this = name_of(vm, receiver(args)).to_lowercase();
            let other = name_of(vm, ref_arg(args, 1)).to_lowercase();
            int(this.cmp(&other) as i32)
        },
    ),
    method(
        "compareTo",
        "(Ljava/lang/Object;)I",
        ACC_PUBLIC | ACC_BRIDGE | ACC_SYNTHETIC,
        |vm, _, args| {
            let this = name_of(vm, receiver(args)).to_lowercase();
            let other = name_of(vm, ref_arg(args, 1)).to_lowercase();
            int(this.cmp(&other) as i32)
        },
    ),
    method(
        "displayName",
        "()Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, args| {
            let name = name_of(vm, receiver(args));
            object(vm.make_string(&name)?)
        },
    ),
    method(
        "toString",
        "()Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, args| {
            let name = name_of(vm, receiver(args));
            object(vm.make_string(&name)?)
        },
    ),
    method("canEncode", "()Z", ACC_PUBLIC, |_, _, _| boolean(true)),
    method(
        "equals",
        "(Ljava/lang/Object;)Z",
        ACC_PUBLIC,
        |vm, _, args| {
            let other = ref_arg(args, 1);
            if other.is_null() || vm.class_of(receiver(args)) != vm.class_of(other) {
                return boolean(false);
            }
            boolean(name_of(vm, receiver(args)) == name_of(vm, other))
        },
    ),
    method("hashCode", "()I", ACC_PUBLIC, |vm, _, args| {
        let name = name_of(vm, receiver(args));
        let mut hash = 0i32;
        for unit in name.encode_utf16() {
            hash = hash.wrapping_mul(31).wrapping_add(i32::from(unit));
        }
        int(hash)
    }),
    method(
        "newEncoder",
        "()Ljava/nio/charset/CharsetEncoder;",
        ACC_PUBLIC,
        |vm, _, args| new_charset_codec(vm, receiver(args), "java/nio/charset/OjvmCharsetEncoder"),
    ),
    method(
        "newDecoder",
        "()Ljava/nio/charset/CharsetDecoder;",
        ACC_PUBLIC,
        |vm, _, args| new_charset_codec(vm, receiver(args), "java/nio/charset/OjvmCharsetDecoder"),
    ),
    method(
        "encode",
        "(Ljava/lang/String;)Ljava/nio/ByteBuffer;",
        ACC_PUBLIC,
        |vm, _, args| {
            let name = name_of(vm, receiver(args));
            let text = vm.string_or_empty(ref_arg(args, 1));
            let bytes = encode(&text, &name);
            object(crate::buffer::byte_buffer_from_bytes(vm, &bytes)?)
        },
    ),
    method(
        "decode",
        "(Ljava/nio/ByteBuffer;)Ljava/nio/CharBuffer;",
        ACC_PUBLIC,
        |vm, _, args| {
            let name = name_of(vm, receiver(args));
            let bytes = crate::buffer::byte_buffer_remaining_bytes(vm, ref_arg(args, 1))?;
            let text = String::from_utf16_lossy(&decode(&bytes, &name));
            object(crate::buffer::char_buffer_from_text(vm, &text)?)
        },
    ),
    method("aliases", "()Ljava/util/Set;", ACC_PUBLIC, |vm, _, args| {
        let canonical = name_of(vm, receiver(args));
        let mut elements = Vec::new();
        for (name, aliases) in CHARSET_ALIASES {
            if canonical == *name {
                for alias in *aliases {
                    elements.push(vm.make_string(alias)?);
                }
            }
        }
        object(crate::util::hash_set_from(vm, &elements)?)
    }),
    method(
        "contains",
        "(Ljava/nio/charset/Charset;)Z",
        ACC_PUBLIC,
        |vm, _, args| {
            let this = name_of(vm, receiver(args));
            let other = name_of(vm, ref_arg(args, 1));
            boolean(charset_contains(&this, &other))
        },
    ),
];

fn new_charset_codec(
    vm: &mut Vm<'_>,
    charset: ObjectRef,
    class_name: &str,
) -> Result<Value, VmError> {
    let class = vm.resolve_class(class_name)?;
    let instance = vm.new_instance(class)?;
    let (declaring, field) = vm.find_field(class, "charset", "Ljava/lang/String;")?;
    let name = name_of(vm, charset);
    let text = vm.make_string(&name)?;
    vm.set_instance_ref(instance, declaring, field, text);
    object(instance)
}

pub(crate) const CHARSET: oxjvm_vm::NativeClass = class(
    "java/nio/charset/Charset",
    Some("java/lang/Object"),
    &["java/lang/Comparable"],
    ACC_PUBLIC,
    &[
        field("name", "Ljava/lang/String;", ACC_PRIVATE, None),
        field(
            "cache",
            "Ljava/util/HashMap;",
            ACC_PRIVATE | ACC_STATIC,
            None,
        ),
    ],
    &CHARSET_METHODS,
    Some(charset_clinit),
);

// -------------------------------------------------------------------------------------------
// StandardCharsets
// -------------------------------------------------------------------------------------------

fn standard_charset_clinit(vm: &mut Vm<'_>) -> Result<(), VmError> {
    let class = vm.resolve_class("java/nio/charset/StandardCharsets")?;
    for (field_name, canonical) in [
        ("UTF_8", "UTF-8"),
        ("UTF_16", "UTF-16"),
        ("UTF_16BE", "UTF-16BE"),
        ("UTF_16LE", "UTF-16LE"),
        ("US_ASCII", "US-ASCII"),
        ("ISO_8859_1", "ISO-8859-1"),
    ] {
        let charset = charset_for_name(vm, canonical)?;
        vm.set_static_value(
            class,
            field_name,
            "Ljava/nio/charset/Charset;",
            Value::Ref(charset),
        );
    }
    Ok(())
}

const STANDARD_CHARSETS_METHODS: [oxjvm_vm::NativeMethodDef; 0] = [];

pub(crate) const STANDARD_CHARSETS: oxjvm_vm::NativeClass = class(
    "java/nio/charset/StandardCharsets",
    Some("java/lang/Object"),
    &[],
    ACC_PUBLIC | ACC_FINAL,
    &[
        field(
            "UTF_8",
            "Ljava/nio/charset/Charset;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
        field(
            "UTF_16",
            "Ljava/nio/charset/Charset;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
        field(
            "UTF_16BE",
            "Ljava/nio/charset/Charset;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
        field(
            "UTF_16LE",
            "Ljava/nio/charset/Charset;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
        field(
            "US_ASCII",
            "Ljava/nio/charset/Charset;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
        field(
            "ISO_8859_1",
            "Ljava/nio/charset/Charset;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
    ],
    &STANDARD_CHARSETS_METHODS,
    Some(standard_charset_clinit),
);

// -------------------------------------------------------------------------------------------
// CharsetEncoder / CharsetDecoder / CoderResult
// -------------------------------------------------------------------------------------------

const CODER_RESULT_METHODS: [oxjvm_vm::NativeMethodDef; 6] = [
    method("isUnderflow", "()Z", ACC_PUBLIC, |vm, _, args| {
        boolean(field_int(vm, receiver(args), "kind") == 1)
    }),
    method("isOverflow", "()Z", ACC_PUBLIC, |vm, _, args| {
        boolean(field_int(vm, receiver(args), "kind") == 2)
    }),
    method("isError", "()Z", ACC_PUBLIC, |vm, _, args| {
        boolean(field_int(vm, receiver(args), "kind") == 3)
    }),
    method("throwException", "()V", ACC_PUBLIC, |vm, _, args| {
        let kind = field_int(vm, receiver(args), "kind");
        if kind == 1 {
            Err(vm.throw_new("java/nio/BufferUnderflowException", None))
        } else if kind == 2 {
            Err(vm.throw_new("java/nio/BufferOverflowException", None))
        } else {
            Err(vm.throw_new(
                "java/nio/charset/MalformedInputException",
                Some("malformed input"),
            ))
        }
    }),
    method("length", "()I", ACC_PUBLIC, |_, _, _| int(0)),
    method(
        "toString",
        "()Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, args| {
            let kind = field_int(vm, receiver(args), "kind");
            let text = match kind {
                1 => "UNDERFLOW",
                2 => "OVERFLOW",
                _ => "malformed input",
            };
            object(vm.make_string(text)?)
        },
    ),
];

fn coder_result_clinit(vm: &mut Vm<'_>) -> Result<(), VmError> {
    let class = vm.resolve_class("java/nio/charset/CoderResult")?;
    for (name, kind) in [("UNDERFLOW", 1), ("OVERFLOW", 2)] {
        let instance = vm.new_instance(class)?;
        set_field_int(vm, instance, "kind", kind);
        vm.set_static_value(
            class,
            name,
            "Ljava/nio/charset/CoderResult;",
            Value::Ref(instance),
        );
    }
    Ok(())
}

pub(crate) const CODER_RESULT: oxjvm_vm::NativeClass = class(
    "java/nio/charset/CoderResult",
    Some("java/lang/Object"),
    &[],
    ACC_PUBLIC,
    &[
        field("kind", "I", ACC_PRIVATE, None),
        field(
            "UNDERFLOW",
            "Ljava/nio/charset/CoderResult;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
        field(
            "OVERFLOW",
            "Ljava/nio/charset/CoderResult;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
    ],
    &CODER_RESULT_METHODS,
    Some(coder_result_clinit),
);

// -------------------------------------------------------------------------------------------
// CodingErrorAction
// -------------------------------------------------------------------------------------------

const CODING_ERROR_ACTION_METHODS: [oxjvm_vm::NativeMethodDef; 1] = [method(
    "toString",
    "()Ljava/lang/String;",
    ACC_PUBLIC,
    |vm, _, args| {
        let this = receiver(args);
        let name = vm
            .read_string_field(this, vm.class_of(this), "name")
            .unwrap_or_default();
        object(vm.make_string(&name)?)
    },
)];

fn coding_error_action_clinit(vm: &mut Vm<'_>) -> Result<(), VmError> {
    let class = vm.resolve_class("java/nio/charset/CodingErrorAction")?;
    for name in ["REPLACE", "IGNORE", "REPORT"] {
        let instance = vm.new_instance(class)?;
        let string = vm.make_string(name)?;
        let (declaring, field) = vm.find_field(class, "name", "Ljava/lang/String;")?;
        vm.set_instance_ref(instance, declaring, field, string);
        vm.set_static_value(
            class,
            name,
            "Ljava/nio/charset/CodingErrorAction;",
            Value::Ref(instance),
        );
    }
    Ok(())
}

pub(crate) const CODING_ERROR_ACTION: oxjvm_vm::NativeClass = class(
    "java/nio/charset/CodingErrorAction",
    Some("java/lang/Object"),
    &[],
    ACC_PUBLIC | ACC_FINAL,
    &[
        field("name", "Ljava/lang/String;", ACC_PRIVATE, None),
        field(
            "REPLACE",
            "Ljava/nio/charset/CodingErrorAction;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
        field(
            "IGNORE",
            "Ljava/nio/charset/CodingErrorAction;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
        field(
            "REPORT",
            "Ljava/nio/charset/CodingErrorAction;",
            ACC_PUBLIC | ACC_STATIC | ACC_FINAL,
            None,
        ),
    ],
    &CODING_ERROR_ACTION_METHODS,
    Some(coding_error_action_clinit),
);

/// The shared `CodingErrorAction` constant `name` (e.g. `REPLACE`).
fn coding_error_action(vm: &mut Vm<'_>, name: &str) -> Result<ObjectRef, VmError> {
    let class = vm.resolve_class("java/nio/charset/CodingErrorAction")?;
    vm.ensure_initialized(class)?;
    Ok(vm
        .read_static_ref_if_set(class, name, "Ljava/nio/charset/CodingErrorAction;")
        .unwrap_or(ObjectRef::NULL))
}

/// Store a coder's malformed/unmappable action, rejecting `null` as the JDK does.
fn set_coder_action(
    vm: &mut Vm<'_>,
    this: ObjectRef,
    field_name: &str,
    action: ObjectRef,
) -> Result<(), VmError> {
    if action.is_null() {
        return Err(vm.throw_new("java/lang/IllegalArgumentException", None));
    }
    let (declaring, field) = vm.find_field(
        vm.class_of(this),
        field_name,
        "Ljava/nio/charset/CodingErrorAction;",
    )?;
    vm.set_instance_ref(this, declaring, field, action);
    Ok(())
}

/// Read a coder's action, defaulting to `REPORT` when it has not been set.
fn get_coder_action(
    vm: &mut Vm<'_>,
    this: ObjectRef,
    field_name: &str,
) -> Result<ObjectRef, VmError> {
    let action = vm
        .read_ref_field(
            this,
            vm.class_of(this),
            field_name,
            "Ljava/nio/charset/CodingErrorAction;",
        )
        .unwrap_or(ObjectRef::NULL);
    if action.is_null() {
        coding_error_action(vm, "REPORT")
    } else {
        Ok(action)
    }
}

/// Whether a UTF-16 unit sequence has no unpaired surrogate.
fn utf16_units_valid(units: &[u16]) -> bool {
    let mut index = 0;
    while index < units.len() {
        let unit = units[index];
        if (0xD800..0xDC00).contains(&unit) {
            match units.get(index + 1) {
                Some(&low) if (0xDC00..0xE000).contains(&low) => index += 2,
                _ => return false,
            }
        } else if (0xDC00..0xE000).contains(&unit) {
            return false;
        } else {
            index += 1;
        }
    }
    true
}

/// `CharsetEncoder.isLegalReplacement`: the bytes must be a well-formed encoded
/// sequence for the charset (no malformed input, no unpaired surrogate).
fn is_legal_replacement(bytes: &[u8], canonical: &str) -> bool {
    match canonical {
        "US-ASCII" => bytes.iter().all(|&byte| byte < 0x80),
        "ISO-8859-1" => true,
        "UTF-16" | "UTF-16BE" | "UTF-16LE" => {
            let mut body = bytes;
            let mut little = canonical == "UTF-16LE";
            if canonical == "UTF-16" {
                little = false;
                if bytes.len() >= 2 {
                    match (bytes[0], bytes[1]) {
                        (0xFE, 0xFF) => body = &bytes[2..],
                        (0xFF, 0xFE) => {
                            body = &bytes[2..];
                            little = true;
                        }
                        _ => {}
                    }
                }
            }
            if body.len() % 2 != 0 {
                return false;
            }
            let combine = if little {
                u16::from_le_bytes
            } else {
                u16::from_be_bytes
            };
            utf16_units_valid(&utf16_units(body, combine))
        }
        "UTF-8" => core::str::from_utf8(bytes).is_ok(),
        _ => true,
    }
}

/// Read a `byte[]` argument into a Rust byte vector.
fn byte_array_bytes(vm: &mut Vm<'_>, array: ObjectRef) -> Result<Vec<u8>, VmError> {
    if array.is_null() {
        return Err(vm.throw_new("java/lang/NullPointerException", None));
    }
    let length = vm.array_length(array)?;
    let mut bytes = Vec::with_capacity(length);
    for index in 0..length {
        bytes.push(vm.array_get(array, index as i32)?.as_int() as u8);
    }
    Ok(bytes)
}

const CHARSET_ENCODER_METHODS: [oxjvm_vm::NativeMethodDef; 16] = [
    method(
        "<init>",
        "(Ljava/nio/charset/Charset;FF)V",
        ACC_PROTECTED,
        |vm, _, args| {
            let this = receiver(args);
            let average = args[2].as_float();
            let max = args[3].as_float();
            let valid = average > 0.0 && max >= average;
            if !valid {
                return Err(vm.throw_new(
                    "java/lang/IllegalArgumentException",
                    Some("Illegal bytes-per-char values"),
                ));
            }
            let name = name_of(vm, ref_arg(args, 1));
            let string = vm.make_string(&name)?;
            let (declaring, field) =
                vm.find_field(vm.class_of(this), "charset", "Ljava/lang/String;")?;
            vm.set_instance_ref(this, declaring, field, string);
            void()
        },
    ),
    method(
        "charset",
        "()Ljava/nio/charset/Charset;",
        ACC_PUBLIC,
        |vm, _, args| {
            let name = vm
                .read_string_field(receiver(args), vm.class_of(receiver(args)), "charset")
                .unwrap_or_default();
            object(charset_for_name(vm, &name)?)
        },
    ),
    method(
        "encode",
        "(Ljava/nio/CharBuffer;)Ljava/nio/ByteBuffer;",
        ACC_PUBLIC,
        |vm, _, args| {
            let name = vm
                .read_string_field(receiver(args), vm.class_of(receiver(args)), "charset")
                .unwrap_or_default();
            let text = crate::buffer::char_buffer_text(vm, ref_arg(args, 1))?;
            let bytes = encode(&text, &name);
            object(crate::buffer::byte_buffer_from_bytes(vm, &bytes)?)
        },
    ),
    method(
        "encode",
        "(Ljava/nio/CharBuffer;Ljava/nio/ByteBuffer;Z)Ljava/nio/charset/CoderResult;",
        ACC_PUBLIC,
        |vm, _, args| {
            let name = vm
                .read_string_field(receiver(args), vm.class_of(receiver(args)), "charset")
                .unwrap_or_default();
            let text = crate::buffer::char_buffer_text(vm, ref_arg(args, 1))?;
            let bytes = encode(&text, &name);
            let target = ref_arg(args, 2);
            let (class, put) =
                vm.resolve_virtual_method(target, "put", "([B)Ljava/nio/ByteBuffer;")?;
            let array = vm.allocate_array_of(oxjvm_vm::ArrayComponent::Byte, bytes.len())?;
            for (index, byte) in bytes.iter().enumerate() {
                vm.array_set(
                    array,
                    index as i32,
                    Value::Int(i32::from(*byte as i8)),
                    true,
                )?;
            }
            vm.invoke_method(class, put, vec![Value::Ref(target), Value::Ref(array)])?;
            object(coder_result(vm, 1)?)
        },
    ),
    method("maxBytesPerChar", "()F", ACC_PUBLIC, |_, _, _| {
        Ok(Value::Float(4.0))
    }),
    method("averageBytesPerChar", "()F", ACC_PUBLIC, |_, _, _| {
        Ok(Value::Float(1.0))
    }),
    method("replacement", "()[B", ACC_PUBLIC, |vm, _, _| {
        object(crate::buffer::byte_buffer_from_bytes(vm, b"?")?)
    }),
    method(
        "reset",
        "()Ljava/nio/charset/CharsetEncoder;",
        ACC_PUBLIC,
        |_vm, _, args| object(receiver(args)),
    ),
    method(
        "flush",
        "()Ljava/nio/charset/CoderResult;",
        ACC_PUBLIC,
        |vm, _, _| object(coder_result(vm, 1)?),
    ),
    method(
        "canEncode",
        "(Ljava/lang/CharSequence;)Z",
        ACC_PUBLIC,
        |_, _, _| boolean(true),
    ),
    method("canEncode", "(C)Z", ACC_PUBLIC, |_, _, _| boolean(true)),
    method(
        "onMalformedInput",
        "(Ljava/nio/charset/CodingErrorAction;)Ljava/nio/charset/CharsetEncoder;",
        ACC_PUBLIC,
        |vm, _, args| {
            let this = receiver(args);
            set_coder_action(vm, this, "malformedInputAction", ref_arg(args, 1))?;
            object(this)
        },
    ),
    method(
        "onUnmappableCharacter",
        "(Ljava/nio/charset/CodingErrorAction;)Ljava/nio/charset/CharsetEncoder;",
        ACC_PUBLIC,
        |vm, _, args| {
            let this = receiver(args);
            set_coder_action(vm, this, "unmappableCharacterAction", ref_arg(args, 1))?;
            object(this)
        },
    ),
    method(
        "malformedInputAction",
        "()Ljava/nio/charset/CodingErrorAction;",
        ACC_PUBLIC,
        |vm, _, args| {
            object(get_coder_action(
                vm,
                receiver(args),
                "malformedInputAction",
            )?)
        },
    ),
    method(
        "unmappableCharacterAction",
        "()Ljava/nio/charset/CodingErrorAction;",
        ACC_PUBLIC,
        |vm, _, args| {
            object(get_coder_action(
                vm,
                receiver(args),
                "unmappableCharacterAction",
            )?)
        },
    ),
    method("isLegalReplacement", "([B)Z", ACC_PUBLIC, |vm, _, args| {
        let this = receiver(args);
        let name = vm
            .read_string_field(this, vm.class_of(this), "charset")
            .unwrap_or_default();
        let bytes = byte_array_bytes(vm, ref_arg(args, 1))?;
        boolean(is_legal_replacement(&bytes, &name))
    }),
];

fn coder_result(vm: &mut Vm<'_>, kind: i32) -> Result<ObjectRef, VmError> {
    let class = vm.resolve_class("java/nio/charset/CoderResult")?;
    vm.ensure_initialized(class)?;
    let name = if kind == 1 { "UNDERFLOW" } else { "OVERFLOW" };
    Ok(vm
        .read_static_ref_if_set(class, name, "Ljava/nio/charset/CoderResult;")
        .unwrap_or(ObjectRef::NULL))
}

pub(crate) const CHARSET_ENCODER: oxjvm_vm::NativeClass = class(
    "java/nio/charset/CharsetEncoder",
    Some("java/lang/Object"),
    &[],
    ACC_PUBLIC | ACC_ABSTRACT,
    &[
        field("charset", "Ljava/lang/String;", ACC_PRIVATE, None),
        field(
            "malformedInputAction",
            "Ljava/nio/charset/CodingErrorAction;",
            ACC_PRIVATE,
            None,
        ),
        field(
            "unmappableCharacterAction",
            "Ljava/nio/charset/CodingErrorAction;",
            ACC_PRIVATE,
            None,
        ),
    ],
    &CHARSET_ENCODER_METHODS,
    None,
);

pub(crate) const OJVM_CHARSET_ENCODER: oxjvm_vm::NativeClass = class(
    "java/nio/charset/OjvmCharsetEncoder",
    Some("java/nio/charset/CharsetEncoder"),
    &[],
    ACC_PUBLIC | ACC_FINAL | ACC_SYNTHETIC,
    &[],
    &[],
    None,
);

const CHARSET_DECODER_METHODS: [oxjvm_vm::NativeMethodDef; 12] = [
    method(
        "<init>",
        "(Ljava/nio/charset/Charset;FF)V",
        ACC_PROTECTED,
        |vm, _, args| {
            let this = receiver(args);
            let average = args[2].as_float();
            let max = args[3].as_float();
            let valid = average > 0.0 && max >= average;
            if !valid {
                return Err(vm.throw_new(
                    "java/lang/IllegalArgumentException",
                    Some("Illegal chars-per-byte values"),
                ));
            }
            let name = name_of(vm, ref_arg(args, 1));
            let string = vm.make_string(&name)?;
            let (declaring, field) =
                vm.find_field(vm.class_of(this), "charset", "Ljava/lang/String;")?;
            vm.set_instance_ref(this, declaring, field, string);
            void()
        },
    ),
    method(
        "charset",
        "()Ljava/nio/charset/Charset;",
        ACC_PUBLIC,
        |vm, _, args| {
            let name = vm
                .read_string_field(receiver(args), vm.class_of(receiver(args)), "charset")
                .unwrap_or_default();
            object(charset_for_name(vm, &name)?)
        },
    ),
    method(
        "decode",
        "(Ljava/nio/ByteBuffer;)Ljava/nio/CharBuffer;",
        ACC_PUBLIC,
        |vm, _, args| {
            let name = vm
                .read_string_field(receiver(args), vm.class_of(receiver(args)), "charset")
                .unwrap_or_default();
            let bytes = crate::buffer::byte_buffer_remaining_bytes(vm, ref_arg(args, 1))?;
            let text = String::from_utf16_lossy(&decode(&bytes, &name));
            object(crate::buffer::char_buffer_from_text(vm, &text)?)
        },
    ),
    method("maxCharsPerByte", "()F", ACC_PUBLIC, |_, _, _| {
        Ok(Value::Float(1.0))
    }),
    method("averageCharsPerByte", "()F", ACC_PUBLIC, |_, _, _| {
        Ok(Value::Float(1.0))
    }),
    method(
        "replacement",
        "()Ljava/lang/String;",
        ACC_PUBLIC,
        |vm, _, _| object(vm.make_string("\u{FFFD}")?),
    ),
    method(
        "reset",
        "()Ljava/nio/charset/CharsetDecoder;",
        ACC_PUBLIC,
        |_vm, _, args| object(receiver(args)),
    ),
    method(
        "decode",
        "(Ljava/nio/ByteBuffer;Ljava/nio/CharBuffer;Z)Ljava/nio/charset/CoderResult;",
        ACC_PUBLIC,
        |vm, _, args| {
            let name = vm
                .read_string_field(receiver(args), vm.class_of(receiver(args)), "charset")
                .unwrap_or_default();
            let bytes = crate::buffer::byte_buffer_remaining_bytes(vm, ref_arg(args, 1))?;
            let text = String::from_utf16_lossy(&decode(&bytes, &name));
            let target = ref_arg(args, 2);
            let (class, put) = vm.resolve_virtual_method(
                target,
                "put",
                "(Ljava/lang/String;)Ljava/nio/CharBuffer;",
            )?;
            let string = vm.make_string(&text)?;
            vm.invoke_method(class, put, vec![Value::Ref(target), Value::Ref(string)])?;
            object(coder_result(vm, 1)?)
        },
    ),
    method(
        "onMalformedInput",
        "(Ljava/nio/charset/CodingErrorAction;)Ljava/nio/charset/CharsetDecoder;",
        ACC_PUBLIC,
        |vm, _, args| {
            let this = receiver(args);
            set_coder_action(vm, this, "malformedInputAction", ref_arg(args, 1))?;
            object(this)
        },
    ),
    method(
        "onUnmappableCharacter",
        "(Ljava/nio/charset/CodingErrorAction;)Ljava/nio/charset/CharsetDecoder;",
        ACC_PUBLIC,
        |vm, _, args| {
            let this = receiver(args);
            set_coder_action(vm, this, "unmappableCharacterAction", ref_arg(args, 1))?;
            object(this)
        },
    ),
    method(
        "malformedInputAction",
        "()Ljava/nio/charset/CodingErrorAction;",
        ACC_PUBLIC,
        |vm, _, args| {
            object(get_coder_action(
                vm,
                receiver(args),
                "malformedInputAction",
            )?)
        },
    ),
    method(
        "unmappableCharacterAction",
        "()Ljava/nio/charset/CodingErrorAction;",
        ACC_PUBLIC,
        |vm, _, args| {
            object(get_coder_action(
                vm,
                receiver(args),
                "unmappableCharacterAction",
            )?)
        },
    ),
];

pub(crate) const CHARSET_DECODER: oxjvm_vm::NativeClass = class(
    "java/nio/charset/CharsetDecoder",
    Some("java/lang/Object"),
    &[],
    ACC_PUBLIC | ACC_ABSTRACT,
    &[
        field("charset", "Ljava/lang/String;", ACC_PRIVATE, None),
        field(
            "malformedInputAction",
            "Ljava/nio/charset/CodingErrorAction;",
            ACC_PRIVATE,
            None,
        ),
        field(
            "unmappableCharacterAction",
            "Ljava/nio/charset/CodingErrorAction;",
            ACC_PRIVATE,
            None,
        ),
    ],
    &CHARSET_DECODER_METHODS,
    None,
);

pub(crate) const OJVM_CHARSET_DECODER: oxjvm_vm::NativeClass = class(
    "java/nio/charset/OjvmCharsetDecoder",
    Some("java/nio/charset/CharsetDecoder"),
    &[],
    ACC_PUBLIC | ACC_FINAL | ACC_SYNTHETIC,
    &[],
    &[],
    None,
);

fn field_int(vm: &Vm<'_>, this: ObjectRef, name: &str) -> i32 {
    let class = vm.class_of(this);
    vm.find_field_opt(class, name, "I")
        .and_then(|(declaring, field)| vm.read_instance_int(this, declaring, field))
        .unwrap_or(0)
}

fn set_field_int(vm: &mut Vm<'_>, this: ObjectRef, name: &str, value: i32) {
    let class = vm.class_of(this);
    if let Some((declaring, field)) = vm.find_field_opt(class, name, "I") {
        vm.set_instance_int(this, declaring, field, value);
    }
}
