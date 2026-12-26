mod r#ref {
    #[test]
    fn r#match() {
        assert_eq!(2 + 2, 4);
    }

    #[test]
    fn r#gen() {
        assert_eq!(3 * 3, 9);
    }
}
