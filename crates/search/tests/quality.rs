//! 搜索效果不能变差:`queries.tsv` 里的问法要能找到想找的任务。
//! 看明细用 `cargo run --release -p search --example eval -- test`。

mod set;

#[test]
fn finds_what_people_mean() {
    let b = set::Bench::new();
    // (组, 至少几成排第一, 前五, 找到)。现在分别是 82/100/100、88/96/100、96/98/100
    for (which, first, five, any) in [("dev", 0.78, 0.95, 1.), ("test", 0.84, 0.94, 1.), ("final", 0.91, 0.95, 1.)] {
        let ranks: Vec<Option<usize>> = set::queries().iter().filter(|q| q.set == which).map(|q| b.rank(q, true)).collect();
        let part = |n: usize| ranks.iter().filter(|r| r.is_some_and(|r| r <= n)).count() as f32 / ranks.len() as f32;
        let got = (part(1), part(5), part(usize::MAX));
        assert!(got.0 >= first && got.1 >= five && got.2 >= any, "{which}:{got:?}");
    }
    for q in set::queries().iter().filter(|q| q.set == "none") {
        assert!(b.search(q.text, true).sure.is_empty(), "{} 不该有确定的结果", q.text);
    }
    // 模型还没准备好时,名字、拼音、错字照样能搜
    for q in set::queries().iter().filter(|q| ["lex", "pinyin", "typo"].contains(&q.kind)) {
        assert!(b.rank(q, false).is_some_and(|r| r <= 3), "{} 只看字面找不到", q.text);
    }
}
