//! 搜索效果的明细:`cargo run -p search --example eval -- dev`(或 test、final;加 `lex` 只看字面)

#[path = "../tests/set/mod.rs"]
mod set;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let which = args.first().map_or("dev", String::as_str);
    let meaning = !args.iter().any(|a| a == "lex");
    let quiet = args.iter().any(|a| a == "quiet");
    let b = set::Bench::new();
    let mut by: std::collections::BTreeMap<&str, Vec<Option<usize>>> = Default::default();
    for q in set::queries().iter().filter(|q| q.set == which) {
        let r = b.search(q.text, meaning);
        let rank = b.rank(q, meaning);
        by.entry(q.kind).or_default().push(rank);
        by.entry("全部").or_default().push(rank);
        if !quiet && rank.is_none_or(|r| r > 1) {
            let names: Vec<&str> = r.sure.iter().map(|f| b.title(&f.id)).chain(["│"]).chain(r.maybe.iter().map(|f| b.title(&f.id))).take(7).collect();
            println!("{} [{}] 第 {rank:?} 共 {}+{}:{}", q.text, q.kind, r.sure.len(), r.maybe.len(), names.join(" / "));
        }
    }
    for (k, v) in by {
        let at = |n: usize| v.iter().filter(|r| r.is_some_and(|r| r <= n)).count();
        println!("{k:8} {} 个:第一 {} · 前三 {} · 前五 {} · 找到 {}", v.len(), at(1), at(3), at(5), at(999));
    }
}
