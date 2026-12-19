struct Assign<'a> {
    attrs: u8,
    left: &'a mut Expr<'a>,
    right: u8,
}

struct Cast<'a> {
    attrs: u8,
    expr: &'a mut Expr<'a>,
}

enum Expr<'a> {
    Assign(Assign<'a>),
    Cast(Cast<'a>),
    Lit(u8),
}

impl Expr<'_> {
    fn replace_attrs(&mut self, new: u8) -> u8 {
        let slot = match self {
            Expr::Assign(e) => &mut e.attrs,
            Expr::Cast(e) => &mut e.attrs,
            Expr::Lit(attrs) => attrs,
        };
        let old = *slot;
        *slot = new;
        old
    }
}

fn attach(e: &mut Expr<'_>, attrs: u8) -> u8 {
    let mut attr_target = e;
    loop {
        attr_target = match attr_target {
            Expr::Assign(e) => &mut **&mut e.left,
            Expr::Cast(e) => &mut **&mut e.expr,
            Expr::Lit(_) => break,
        };
    }
    let old = attr_target.replace_attrs(0);
    attr_target.replace_attrs(attrs + old)
}

fn main() {
    let mut lit = Expr::Lit(1);
    let mut cast = Expr::Cast(Cast { attrs: 2, expr: &mut lit });
    let mut assign = Expr::Assign(Assign { attrs: 3, left: &mut cast, right: 4 });
    let _ = attach(&mut assign, 9);
    if let Expr::Assign(e) = &assign {
        let _ = e.right;
    }
}
