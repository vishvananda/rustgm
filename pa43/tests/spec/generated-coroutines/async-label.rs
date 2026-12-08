fn main() {
    'outer: loop {
        let _future = async { break 'outer; };
        break;
    }
}
