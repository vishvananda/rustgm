struct State<'a, 'env> {
    source: &'a u32,
    env: &'env u32,
}
struct Data<'a> {
    state: State<'a, 'a>,
    text: String,
}
struct Template<'env> {
    source: u32,
    env: &'env u32,
}
struct Captured<'env> {
    owner: Template<'env>,
    value: usize,
}
impl<'env> Captured<'env> {
    fn build<E>(
        owner: Template<'env>,
        make: impl for<'a> FnOnce(&'a Template<'env>) -> Result<Data<'a>, E>,
    ) -> Result<Self, E> {
        let data = make(&owner)?;
        let value = data.text.len() + *data.state.source as usize + *data.state.env as usize;
        Ok(Self { owner, value })
    }
}
impl<'env> Template<'env> {
    fn eval(&self, out: &mut String) -> Result<State<'_, 'env>, ()> {
        out.push('a');
        Ok(State {
            source: &self.source,
            env: self.env,
        })
    }
    fn capture(self, write: bool) -> Result<Captured<'env>, ()> {
        Captured::build(self, move |template| -> Result<Data<'_>, ()> {
            let mut text = String::new();
            let state = if write {
                template.eval(&mut text)?
            } else {
                template.eval(&mut String::new())?
            };
            #[cfg(escape)]
            let source = 1;
            #[cfg(escape)]
            let state = State {
                source: &source,
                env: state.env,
            };
            Ok(Data { state, text })
        })
    }
}
fn main() {
    let env = 1u32;
    let value = Template {
        source: 40,
        env: &env,
    }
    .capture(true)
    .unwrap()
    .value;
    println!("{}", value);
}
