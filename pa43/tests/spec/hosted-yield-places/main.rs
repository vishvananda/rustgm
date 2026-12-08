#![feature(gen_blocks)]

struct Row {
    columns: [u32; 2],
}

fn take_index(index: *mut usize) -> usize {
    let selected = unsafe { *index };
    unsafe { *index = selected + 1 };
    selected
}

fn check_destination() {
    let mut index = 0usize;
    let pointer = &raw mut index;
    let mut steps = gen move {
        let mut rows = [
            [Row { columns: [10, 11] }, Row { columns: [12, 13] }],
            [Row { columns: [20, 21] }, Row { columns: [22, 23] }],
        ];
        rows[take_index(pointer)][{
            yield 41;
            take_index(pointer)
        }]
        .columns[{
            yield 43;
            1
        }] = 97;
        yield rows[0][1].columns[1];
        yield rows[1][1].columns[1];
    };
    assert_eq!(steps.next(), Some(41));
    assert_eq!(unsafe { *pointer }, 1);
    let mut steps = steps;
    assert_eq!(steps.next(), Some(43));
    assert_eq!(unsafe { *pointer }, 2);
    unsafe { *pointer = 0 };
    let mut steps = steps;
    assert_eq!(steps.next(), Some(97));
    assert_eq!(steps.next(), Some(23));
    assert_eq!(steps.next(), None);
    assert_eq!(unsafe { *pointer }, 0);
}

fn check_join(first_branch: bool) {
    let mut index = 1usize;
    let pointer = &raw mut index;
    let mut steps = gen move {
        let rows = [[10u32, 11], [20, 21]];
        let selected = rows[take_index(pointer)][{
            if first_branch {
                yield 61;
            } else {
                yield 63;
            }
            0
        }];
        yield selected;
    };
    assert_eq!(steps.next(), Some(if first_branch { 61 } else { 63 }));
    assert_eq!(unsafe { *pointer }, 2);
    unsafe { *pointer = 0 };
    let mut moved = steps;
    assert_eq!(moved.next(), Some(20));
    assert_eq!(moved.next(), None);
    assert_eq!(unsafe { *pointer }, 0);
}

fn main() {
    check_destination();
    check_join(true);
    check_join(false);
    println!("generator retained its checked places through movement and joins");
}
