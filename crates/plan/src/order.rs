//! 手动排序用的位置:字符串,按字典序比较。
//!
//! 任意两个位置之间总能再插一个,所以移动一个任务只改它自己的 `ord`,
//! 两台电脑各自拖动不同的任务时不会互相覆盖。

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

fn digit(c: u8) -> usize {
    DIGITS.iter().position(|d| *d == c).unwrap_or(0)
}

/// `a` 和 `b` 之间的一个位置(`None` = 没有边界)。结果不以 `0` 结尾,所以它前面总还能再插。
/// `a >= b` 时当作没有上界。
pub fn between(a: Option<&str>, b: Option<&str>) -> String {
    let a = a.unwrap_or("").as_bytes();
    let mut b = b.filter(|b| a < b.as_bytes() && b.bytes().any(|c| c != b'0')).map(str::as_bytes);
    let mut out = String::new();
    let mut i = 0;
    loop {
        let lo = a.get(i).map_or(0, |c| digit(*c));
        let hi = b.map_or(62, |b| b.get(i).map_or(0, |c| digit(*c)));
        if lo == hi {
            out.push(DIGITS[lo] as char);
        } else if hi > lo + 1 {
            // 在两端加时靠近那一端,一直往一个方向加时长得慢
            let mid = match (a.len() > i, b.is_some()) {
                (true, false) => lo + 1,
                (false, true) => hi - 1,
                _ => (lo + hi) / 2,
            };
            out.push(DIGITS[mid] as char);
            return out;
        } else {
            // 相邻:取小的那个,后面不再受上界限制
            out.push(DIGITS[lo] as char);
            b = None;
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(a: Option<&str>, b: Option<&str>) -> String {
        let m = between(a, b);
        assert!(a.is_none_or(|a| a < m.as_str()), "{a:?} < {m}");
        assert!(b.is_none_or(|b| m.as_str() < b), "{m} < {b:?}");
        assert!(!m.ends_with('0'), "{m}");
        m
    }

    #[test]
    fn ends_stay_short() {
        let (mut top, mut bottom) = (check(None, None), check(None, None));
        for _ in 0..1000 {
            top = check(None, Some(&top));
            bottom = check(Some(&bottom), None);
        }
        assert!(top.len() < 40 && bottom.len() < 40, "{} {}", top.len(), bottom.len());
    }

    #[test]
    fn always_room() {
        let mut v = vec![check(None, None)];
        let mut x = 7usize;
        for _ in 0..2000 {
            x = (x.wrapping_mul(1_103_515_245) + 12_345) & 0x7fff_ffff;
            let i = x % (v.len() + 1);
            let m = check(i.checked_sub(1).map(|i| v[i].as_str()), v.get(i).map(String::as_str));
            v.insert(i, m);
        }
        assert!(v.windows(2).all(|w| w[0] < w[1]));
        // 一直插在同一处
        let (a, mut b) = ("V".to_string(), "W".to_string());
        for _ in 0..200 {
            b = check(Some(&a), Some(&b));
        }
    }

    #[test]
    fn bad_bounds() {
        assert!(between(Some("b"), Some("a")).as_str() > "b");
        assert!(between(Some("a"), Some("a")).as_str() > "a");
        // 别处写来的全是 0 的位置:不死循环
        let _ = between(None, Some("000"));
    }
}
