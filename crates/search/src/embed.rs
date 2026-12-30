//! 语义模型:把一句话变成 512 个数,意思相近的两句话方向也相近。
//!
//! BAAI/bge-small-zh-v1.5(4 层 BERT,MIT 许可),权重压成 8 位整数编进程序(见 `tools/gen_model.py`)。
//! 只有推理,没有别的框架:分词、注意力、前馈,和原模型逐步一致。

use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::is_combining_mark;

pub const DIM: usize = 512;
const LAYERS: usize = 4;
const HEADS: usize = 8;
const HEAD: usize = DIM / HEADS;
const FF: usize = 2048;
const VOCAB: usize = 21128;
/// 模型最多认 512 个词,任务里的一行用不到这么多
const MAX_TOKENS: usize = 128;
const CLS: u32 = 101;
const SEP: u32 = 102;
const UNK: u32 = 100;

static WEIGHTS: &[u8] = include_bytes!("../model/bge-small-zh-v1.5.i8");
static WORDS: &str = include_str!("../model/vocab.txt");

/// 依次读出文件里的张量
struct Reader(&'static [u8]);

impl Reader {
    fn take(&mut self, n: usize) -> &'static [u8] {
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }
    fn floats(&mut self, n: usize) -> Vec<f32> {
        self.take(n * 4).as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect()
    }
    fn table(&mut self, rows: usize) -> Table {
        Table { scale: self.floats(rows), data: self.take(rows * DIM) }
    }
    fn linear(&mut self, input: usize, output: usize) -> Linear {
        let scale = self.floats(output);
        let data = self.take(input * output);
        let w = data.chunks_exact(input).zip(&scale).flat_map(|(row, s)| row.iter().map(move |b| f32::from(*b as i8) * s)).collect();
        Linear { input, output, w, b: self.floats(output) }
    }
    fn norm(&mut self) -> Norm {
        Norm { w: self.floats(DIM), b: self.floats(DIM) }
    }
}

/// 查表的权重:只用到几行,留在程序文件里不展开
struct Table {
    scale: Vec<f32>,
    data: &'static [u8],
}

impl Table {
    fn add(&self, row: usize, out: &mut [f32]) {
        let s = self.scale[row];
        for (o, b) in out.iter_mut().zip(&self.data[row * DIM..][..DIM]) {
            *o += f32::from(*b as i8) * s;
        }
    }
}

struct Linear {
    input: usize,
    output: usize,
    w: Vec<f32>,
    b: Vec<f32>,
}

impl Linear {
    /// `x` 每行一个词
    fn run(&self, x: &[f32]) -> Vec<f32> {
        let n = x.len() / self.input;
        let mut y: Vec<f32> = self.b.iter().copied().cycle().take(n * self.output).collect();
        // w 按 (输出, 输入) 存,转置着乘
        multiply(n, self.input, self.output, x, (self.input, 1), &self.w, (1, self.input), &mut y);
        y
    }
}

struct Norm {
    w: Vec<f32>,
    b: Vec<f32>,
}

impl Norm {
    fn run(&self, x: &mut [f32]) {
        for row in x.chunks_exact_mut(DIM) {
            let mean = row.iter().sum::<f32>() / DIM as f32;
            let var = row.iter().map(|v| (v - mean) * (v - mean)).sum::<f32>() / DIM as f32;
            let k = 1. / (var + 1e-12).sqrt();
            for ((v, w), b) in row.iter_mut().zip(&self.w).zip(&self.b) {
                *v = (*v - mean) * k * w + b;
            }
        }
    }
}

/// `out += a × b`;a 是 m×k,b 是 k×n,步长是 (行, 列)
#[allow(clippy::too_many_arguments)]
fn multiply(m: usize, k: usize, n: usize, a: &[f32], sa: (usize, usize), b: &[f32], sb: (usize, usize), out: &mut [f32]) {
    if m == 0 || n == 0 || k == 0 {
        return;
    }
    let last = |r: usize, c: usize, s: (usize, usize)| (r - 1) * s.0 + (c - 1) * s.1;
    assert!(last(m, k, sa) < a.len() && last(k, n, sb) < b.len() && m * n <= out.len());
    // SAFETY:上面核对过三个矩阵都在各自的切片里,`out` 是独占的
    unsafe {
        matrixmultiply::sgemm(
            m, k, n, 1., a.as_ptr(), sa.0 as isize, sa.1 as isize, b.as_ptr(), sb.0 as isize, sb.1 as isize, 1., out.as_mut_ptr(), n as isize, 1,
        );
    }
}

/// 误差函数(Abramowitz & Stegun 7.1.26,误差小于 1.5e-7)
fn erf(x: f32) -> f32 {
    let t = 1. / (1. + 0.327_591_1 * x.abs());
    let p = t * (0.254_829_6 + t * (-0.284_496_74 + t * (1.421_413_7 + t * (-1.453_152 + t * 1.061_405_4))));
    (1. - p * (-x * x).exp()).copysign(x)
}

fn gelu(x: f32) -> f32 {
    0.5 * x * (1. + erf(x * std::f32::consts::FRAC_1_SQRT_2))
}

struct Layer {
    query: Linear,
    key: Linear,
    value: Linear,
    out: Linear,
    out_norm: Norm,
    up: Linear,
    down: Linear,
    down_norm: Norm,
}

impl Layer {
    /// `x` 是几句话接在一起,`ends` 是每句话到第几个词为止
    fn run(&self, x: Vec<f32>, ends: &[usize]) -> Vec<f32> {
        let (q, k, v) = (self.query.run(&x), self.key.run(&x), self.value.run(&x));
        let mut mixed = vec![0.; x.len()];
        let mut from = 0;
        for end in ends {
            let (n, rows) = (end - from, from * DIM);
            for at in (0..HEADS).map(|h| rows + h * HEAD) {
                let mut att = vec![0.; n * n];
                multiply(n, HEAD, n, &q[at..], (DIM, 1), &k[at..], (1, DIM), &mut att);
                for row in att.chunks_exact_mut(n) {
                    let k = 1. / (HEAD as f32).sqrt();
                    let max = row.iter().copied().fold(f32::MIN, f32::max);
                    row.iter_mut().for_each(|a| *a = ((*a - max) * k).exp());
                    let sum: f32 = row.iter().sum();
                    row.iter_mut().for_each(|a| *a /= sum);
                }
                let mut part = vec![0.; n * HEAD];
                multiply(n, n, HEAD, &att, (n, 1), &v[at..], (DIM, 1), &mut part);
                for (to, from) in mixed[at..].chunks_mut(DIM).zip(part.chunks_exact(HEAD)) {
                    to[..HEAD].copy_from_slice(from);
                }
            }
            from = *end;
        }
        let x = add(self.out.run(&mixed), &x, &self.out_norm);
        let mut up = self.up.run(&x);
        up.iter_mut().for_each(|v| *v = gelu(*v));
        add(self.down.run(&up), &x, &self.down_norm)
    }
}

fn add(mut y: Vec<f32>, x: &[f32], norm: &Norm) -> Vec<f32> {
    y.iter_mut().zip(x).for_each(|(a, b)| *a += b);
    norm.run(&mut y);
    y
}

pub struct Embedder {
    vocab: HashMap<&'static str, u32>,
    word: Table,
    position: Table,
    segment: Table,
    norm: Norm,
    layers: Vec<Layer>,
}

impl Embedder {
    /// 约 50 MB 内存
    pub fn load() -> Embedder {
        let mut r = Reader(WEIGHTS);
        assert_eq!(r.take(8), b"QYEM0001");
        let e = Embedder {
            vocab: WORDS.lines().zip(0..).collect(),
            word: r.table(VOCAB),
            position: r.table(512),
            segment: r.table(2),
            norm: r.norm(),
            layers: (0..LAYERS)
                .map(|_| Layer {
                    query: r.linear(DIM, DIM),
                    key: r.linear(DIM, DIM),
                    value: r.linear(DIM, DIM),
                    out: r.linear(DIM, DIM),
                    out_norm: r.norm(),
                    up: r.linear(DIM, FF),
                    down: r.linear(FF, DIM),
                    down_norm: r.norm(),
                })
                .collect(),
        };
        assert!(r.0.is_empty(), "模型文件的长度不对");
        e
    }

    fn tokens(&self, text: &str) -> Vec<u32> {
        let mut words: Vec<String> = Vec::new();
        let mut open = false;
        for c in text.to_lowercase().nfd().filter(|c| !is_combining_mark(*c)) {
            if c.is_whitespace() || c.is_control() {
                open = false;
            } else if is_han(c) || is_punct(c) {
                words.push(c.into());
                open = false;
            } else if open && let Some(w) = words.last_mut() {
                w.push(c);
            } else {
                words.push(c.into());
                open = true;
            }
        }
        let mut out = vec![CLS];
        for w in &words {
            let from = out.len();
            let mut at = 0;
            // 从左到右,每次取词表里最长的一段
            while at < w.len() {
                let piece = w[at..].char_indices().map(|(i, c)| at + i + c.len_utf8()).rev().find_map(|end| {
                    let s = &w[at..end];
                    let id = if at == 0 { self.vocab.get(s) } else { self.vocab.get(format!("##{s}").as_str()) };
                    id.map(|id| (*id, end))
                });
                let Some((id, end)) = piece else {
                    out.truncate(from);
                    out.push(UNK);
                    break;
                };
                out.push(id);
                at = end;
            }
            if out.len() >= MAX_TOKENS {
                break;
            }
        }
        out.truncate(MAX_TOKENS - 1);
        out.push(SEP);
        out
    }

    /// 长度为 1 的向量
    pub fn embed(&self, text: &str) -> Vec<f32> {
        self.embed_all(&[text]).remove(0)
    }

    /// 几句话一起算,比一句一句算快得多;结果一样
    pub fn embed_all(&self, texts: &[&str]) -> Vec<Vec<f32>> {
        let ids: Vec<Vec<u32>> = texts.iter().map(|t| self.tokens(t)).collect();
        let ends: Vec<usize> = ids.iter().scan(0, |n, t| { *n += t.len(); Some(*n) }).collect();
        let mut x = vec![0.; ends.last().copied().unwrap_or(0) * DIM];
        let places = ids.iter().flat_map(|t| t.iter().enumerate());
        for (row, (i, id)) in x.chunks_exact_mut(DIM).zip(places) {
            self.word.add(*id as usize, row);
            self.position.add(i, row);
            self.segment.add(0, row);
        }
        self.norm.run(&mut x);
        for l in &self.layers {
            x = l.run(x, &ends);
        }
        // 这个模型用第一个词的结果代表整句
        let starts = std::iter::once(0).chain(ends).take(texts.len());
        starts
            .map(|s| {
                let v = &x[s * DIM..][..DIM];
                let k = 1. / v.iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-9);
                v.iter().map(|v| v * k).collect()
            })
            .collect()
    }
}

pub(crate) fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{2fa1f}')
}

fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation()
        || matches!(c, '·' | '«' | '»' | '¡' | '¿' | '§' | '¶' | '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205e}'
            | '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}' | '\u{3014}'..='\u{301f}' | '\u{30fb}'
            | '\u{ff01}'..='\u{ff0f}' | '\u{ff1a}'..='\u{ff20}' | '\u{ff3b}'..='\u{ff40}' | '\u{ff5b}'..='\u{ff65}')
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 和 numpy 按原模型结构算的结果一致(同一份 8 位权重)
    #[test]
    fn same_as_reference() {
        let e = Embedder::load();
        assert_eq!(e.tokens("给牙医打电话预约复查"), [101, 5314, 4280, 1278, 2802, 4510, 6413, 7564, 5276, 1908, 3389, 102]);
        assert_eq!(e.tokens("CAFÉ,写 v2.0 文档!"), [101, 8377, 117, 1091, 9636, 119, 121, 3152, 3440, 106, 102]);
        let cases: [(&str, [f32; 6]); 4] = [
            ("给牙医打电话预约复查", [-0.0716, -0.0373, 0.0758, -0.0141, -0.0642, -0.0044]),
            ("Review the pull request about sync retries", [-0.0114, 0.0305, 0.0175, -0.0494, 0.0255, -0.0326]),
            ("CAFÉ,写 v2.0 文档!", [0.038, 0.0209, 0.0549, -0.0443, -0.0172, -0.0709]),
            ("看牙", [-0.0683, -0.0304, 0.0978, 0.0179, -0.0605, -0.0172]),
        ];
        let together = e.embed_all(&cases.map(|c| c.0));
        for ((text, want), many) in cases.iter().zip(&together) {
            let one = e.embed(text);
            assert!(one.iter().zip(want).all(|(a, b)| (a - b).abs() < 2e-4), "{text}:{:?}", &one[..6]);
            assert!(one.iter().zip(many).all(|(a, b)| (a - b).abs() < 1e-5), "{text}:一起算的不一样");
        }
        let dot = |a: &[f32], b: &[f32]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
        assert!((dot(&together[0], &together[3]) - 0.6312).abs() < 1e-3);
    }

    #[test]
    fn odd_input() {
        let e = Embedder::load();
        for s in ["", " \n", "\u{0}", "🎉🎉", &"长".repeat(5000), &"x".repeat(5000)] {
            assert!(e.embed(s).iter().all(|v| v.is_finite()));
        }
        assert!(e.embed_all(&[]).is_empty());
    }
}
