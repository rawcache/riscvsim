// Add the numbers from 1 to 5.
fn add(a: i32, b: i32) -> i32 {
    a + b
}

fn main() {
    let mut sum = 0;
    for i in 1..=5 {
        sum = add(sum, i);
    }
    println!("{}", sum);
}
