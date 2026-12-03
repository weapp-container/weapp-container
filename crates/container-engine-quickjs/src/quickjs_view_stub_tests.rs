    use super::*;

    #[test]
    fn view_never_falls_back_without_native_feature() {
        let error = QuickJsViewEngine::new(QuickJsConfig::default()).unwrap_err();
        assert_eq!(error.code, ViewEngineErrorCode::Unavailable);
    }
