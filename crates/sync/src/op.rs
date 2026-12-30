//! 操作日志里的一行:JSON 编解码、校验。
//!
//! 只有一种操作 `set`:给一个对象(清单、任务、步骤)的若干字段赋值。新建就是第一次赋值,
//! 删除就是 `deleted = true`。每个字段各自按印记合并,所以两台电脑同时改同一个任务的
//! 标题和日期,两处改动都留下。
//!
//! ```text
//! {"s":12,"h":117741977600000000,"op":"set","k":"task","id":"8f3a…","f":{"title":"买牛奶","due":"2026-12-27"}}
//! ```
//!
//! 不认识的 `k` 和字段照样保存、合并(新版本加字段时旧版本不会丢数据);不认识的 `op` 则停下。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 一个字符串字段最多几个字符
pub const MAX_TEXT_CHARS: usize = 20_000;
/// 一条操作最多几个字段
pub const MAX_FIELDS: usize = 32;

pub type Fields = BTreeMap<String, Value>;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Op {
    Set { k: String, id: String, f: Fields },
}

fn name_ok(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 字段的值只能是标量
pub fn value_ok(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(_) | Value::Number(_) => true,
        Value::String(s) => s.chars().count() <= MAX_TEXT_CHARS,
        _ => false,
    }
}

impl Op {
    /// 各台电脑用同一套校验:不合规的跳过,跳过的结果也一致
    pub fn valid(&self) -> bool {
        match self {
            Op::Set { k, id, f } => {
                name_ok(k, 16)
                    && name_ok(id, 64)
                    && !f.is_empty()
                    && f.len() <= MAX_FIELDS
                    && f.iter().all(|(n, v)| name_ok(n, 32) && value_ok(v))
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    /// 本设备的序号,从 1 起、连续
    pub s: u64,
    /// HLC
    pub h: u64,
    #[serde(flatten)]
    pub op: Op,
}

/// 解析一行的结果
#[derive(Debug, PartialEq)]
pub enum Parsed {
    Ok(Entry),
    /// 不是合法的 JSON 或不合规:跳过并计数
    Bad,
    /// 有 `s`、`h`,但 `op` 不认识(新版本才有的操作):停在这里,不跳过
    Unknown { s: u64, op: String },
}

const KNOWN: [&str; 1] = ["set"];

pub fn parse_line(line: &str) -> Parsed {
    let Ok(v) = serde_json::from_str::<Value>(line) else { return Parsed::Bad };
    match serde_json::from_value::<Entry>(v.clone()) {
        Ok(e) if e.s > 0 && e.op.valid() => Parsed::Ok(e),
        Ok(_) => Parsed::Bad,
        Err(_) => {
            let s = v.get("s").and_then(Value::as_u64);
            let op = v.get("op").and_then(Value::as_str);
            match (s, op) {
                (Some(s), Some(op)) if s > 0 && !KNOWN.contains(&op) => Parsed::Unknown { s, op: op.to_string() },
                _ => Parsed::Bad,
            }
        }
    }
}

pub fn to_line(e: &Entry) -> String {
    serde_json::to_string(e).expect("操作总能编码")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn set(k: &str, id: &str, f: Value) -> Op {
        Op::Set { k: k.into(), id: id.into(), f: serde_json::from_value(f).unwrap() }
    }

    #[test]
    fn roundtrip() {
        let e = Entry { s: 12, h: 117_741_977_600_000_000, op: set("task", "ab12", json!({"title": "买牛奶", "due": null, "star": true})) };
        let line = to_line(&e);
        assert_eq!(line, r#"{"s":12,"h":117741977600000000,"op":"set","k":"task","id":"ab12","f":{"due":null,"star":true,"title":"买牛奶"}}"#);
        assert_eq!(parse_line(&line), Parsed::Ok(e));
    }

    #[test]
    fn bad_and_unknown() {
        assert_eq!(parse_line("not json"), Parsed::Bad);
        assert_eq!(parse_line(r#"{"s":1,"h":1,"op":"set","k":"task","id":"a","f":{}}"#), Parsed::Bad);
        assert_eq!(parse_line(r#"{"s":1,"h":1,"op":"set","k":"task","id":"a b","f":{"x":1}}"#), Parsed::Bad);
        assert_eq!(parse_line(r#"{"s":1,"h":1,"op":"set","k":"task","id":"a","f":{"x":[1]}}"#), Parsed::Bad);
        assert_eq!(parse_line(r#"{"s":0,"h":1,"op":"set","k":"task","id":"a","f":{"x":1}}"#), Parsed::Bad);
        // 认识的 op 缺字段:坏行,不是新版本
        assert_eq!(parse_line(r#"{"s":3,"h":1,"op":"set","k":"task"}"#), Parsed::Bad);
        assert_eq!(parse_line(r#"{"s":3,"h":1,"op":"attach","k":"task"}"#), Parsed::Unknown { s: 3, op: "attach".into() });
        let long = "字".repeat(MAX_TEXT_CHARS + 1);
        assert!(!set("task", "a", json!({ "note": long })).valid());
    }
}
