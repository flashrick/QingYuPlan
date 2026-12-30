//! 各步要多久:`cargo run --release -p search --example speed`

use std::time::Instant;

use plan::{Model, Task};
use search::{Embedder, Index};

fn main() {
    let t = Instant::now();
    let e = Embedder::load();
    println!("载入模型 {:?}", t.elapsed());
    let many = vec!["给牙医打电话预约复查"; 16];
    let t = Instant::now();
    e.embed_all(&many);
    println!("16 行一起算,每行 {:?}", t.elapsed() / 16);
    for s in ["看牙", "给牙医打电话预约复查", "整理季度报告,发给团队确认,重点写同步功能的进展,数据用上周五导出的那一份"] {
        let t = Instant::now();
        for _ in 0..10 {
            std::hint::black_box(e.embed(s));
        }
        println!("算向量({} 字){:?}", s.chars().count(), t.elapsed() / 10);
    }
    let words = ["给牙医打电话", "买牛奶", "续签护照", "Review the pull request", "整理季度报告", "预约体检", "修自行车", "报销差旅费"];
    let tasks = (0..10_000).map(|i| Task { id: format!("{i}"), title: format!("{} {} 第{i}次", words[i % 8], words[i / 8 % 8]), note: words[i / 64 % 8].repeat(5), ..Task::default() });
    let m = Model { tasks: tasks.collect(), ..Model::default() };
    let mut index = Index::default();
    let t = Instant::now();
    index.update(&m);
    println!("1 万个任务:建索引 {:?}", t.elapsed());
    let t = Instant::now();
    index.update(&m);
    println!("  没有变化时更新 {:?}", t.elapsed());
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
    for q in ["牙医", "牙医复查", "上周 yayi", "bxclf", "看病 pull"] {
        let t = Instant::now();
        let r = index.search(&m, q, today, None);
        println!("  搜 {q}:{:?},{} 个", t.elapsed(), r.len());
    }
}
