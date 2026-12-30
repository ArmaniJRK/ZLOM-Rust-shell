#[derive(serde::Serialize, serde::Deserialize, Debug)]
struct Punkt {
    x: i32,
    y: i32,
}

fn main() {
    let p = Punkt { x: 20, y: 22 };
    let j = serde_json::to_string(&p).unwrap();
    let q: Punkt = serde_json::from_str(&j).unwrap();
    println!("{} suma={}", j, q.x + q.y);
}
