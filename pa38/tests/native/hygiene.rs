//! Call-site, mixed-site and def-site spans in a native program.
hygiene::mixed_site_item!();

fn main() {
    hygiene::call_site_let!();
    hygiene::bind!(y);
    let x2 = {
        let x = "outer";
        hygiene::mixed_site_let!();
        x
    };
    println!("{x} {y} {x2} {} {MIXED}", hygiene::mixed_site_block!());
}
