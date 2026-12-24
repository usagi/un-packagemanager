fn main() {
    let input = std::fs::read(std::env::args_os().nth(1).unwrap()).unwrap();
    println!("{}", unpm_plan::plan(&input));
}
