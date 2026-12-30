//! 近义词和中英对照(`words.txt`):一行是一组,组里的词互相能搜到。
//!
//! 语义模型对中文互搜够用,但中文搜英文任务很弱,主要靠这张表。

use std::collections::HashMap;
use std::sync::LazyLock;

pub(crate) struct Words {
    /// 词 → 和它同组的词(不含自己)
    near: HashMap<Vec<char>, Vec<Vec<char>>>,
    longest: usize,
}

pub(crate) static WORDS: LazyLock<Words> = LazyLock::new(|| {
    let mut near: HashMap<Vec<char>, Vec<Vec<char>>> = HashMap::new();
    for line in include_str!("words.txt").lines() {
        let group: Vec<Vec<char>> = line.split_whitespace().map(|w| w.chars().collect()).collect();
        for w in &group {
            let to = near.entry(w.clone()).or_default();
            for other in &group {
                if other != w && !to.contains(other) {
                    to.push(other.clone());
                }
            }
        }
    }
    Words { longest: near.keys().map(Vec::len).max().unwrap_or(0), near }
});

impl Words {
    fn get(&'static self, w: &[char]) -> Option<&'static [Vec<char>]> {
        self.near.get(w).map(Vec::as_slice)
    }

    /// `s` 开头的词,长的在前:(词长, 同组的词)
    pub fn starting(&'static self, s: &[char]) -> impl Iterator<Item = (usize, &'static [Vec<char>])> {
        (2..=s.len().min(self.longest)).rev().filter_map(|n| self.get(&s[..n]).map(|g| (n, g)))
    }

    /// 整个英文词,单复数都认
    pub fn whole(&'static self, w: &[char]) -> Option<&'static [Vec<char>]> {
        self.get(w).or_else(|| w.strip_suffix(&['s']).and_then(|w| self.get(w)))
    }
}
