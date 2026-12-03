    use super::*;

    #[test]
    fn hex_encode_preserves_lowercase_byte_order() {
        assert_eq!(hex_encode(&[0x00, 0x01, 0x0f, 0x10, 0xff]), "00010f10ff");
    }

    fn manifest() -> ContainerManifestV1 {
        let mut m = ContainerManifestV1::default();
        m.compiler.commit = "abc123".into();
        m.app = AppInfo {
            app_json: "app.json".into(),
            entry_module: "app.js".into(),
        };
        m.assets.push(Asset {
            path: "app.js".into(),
            sha256: "a".repeat(64),
            mime: "text/javascript".into(),
            size: 3,
        });
        m
    }

    #[test]
    fn module_dependencies_are_optional_and_must_reference_declared_modules() {
        let mut m = manifest();
        m.modules.push(Module {
            id: "module:app.js".into(),
            sha256: "b".repeat(64),
            format: ModuleFormat::Commonjs,
            scope: ModuleScope::App,
            dependencies: vec![],
        });
        let json = serde_json::to_value(&m).unwrap();
        assert!(json["modules"][0].get("dependencies").is_none());
        m.modules[0].dependencies = vec!["module:missing.js".into()];
        assert!(matches!(
            m.validate(),
            Err(ManifestError::InvalidField {
                field: "modules.dependencies",
                ..
            })
        ));
    }

    fn game_manifest() -> ContainerManifestV1 {
        let mut manifest = manifest();
        manifest.schema_version = GAME_MANIFEST_SCHEMA_VERSION;
        manifest.app = AppInfo {
            app_json: "game.json".into(),
            entry_module: "game.js".into(),
        };
        manifest.assets.clear();
        manifest.modules = vec![
            Module {
                id: "module:game.json".into(),
                sha256: "a".repeat(64),
                format: ModuleFormat::Json,
                scope: ModuleScope::App,
                dependencies: vec![],
            },
            Module {
                id: "module:game.js".into(),
                sha256: "b".repeat(64),
                format: ModuleFormat::Commonjs,
                scope: ModuleScope::App,
                dependencies: vec![],
            },
        ];
        manifest
    }

    #[test]
    fn game_manifest_requires_app_scoped_game_entry_modules() {
        let valid = game_manifest();
        assert!(valid.is_game());
        valid.validate().unwrap();

        let mut invalid = valid.clone();
        invalid.modules[0].format = ModuleFormat::Commonjs;
        assert!(invalid.validate().is_err());

        let mut invalid = valid.clone();
        invalid.modules[1].scope = ModuleScope::Page;
        assert!(invalid.validate().is_err());

        let mut invalid = valid.clone();
        invalid.modules.push(Module {
            id: "module:utils.js".into(),
            sha256: "c".repeat(64),
            format: ModuleFormat::Commonjs,
            scope: ModuleScope::Page,
            dependencies: vec![],
        });
        assert!(invalid.validate().is_err());

        let mut invalid = valid.clone();
        invalid.routes.push(Route {
            id: "route:page".into(),
            path: "page".into(),
            kind: RouteKind::Page,
            config: None,
            entry_module: "page.js".into(),
        });
        assert!(invalid.validate().is_err());
    }

    #[test]
    fn game_manifest_rejects_page_view_resources_and_legacy_game_metadata() {
        let valid = game_manifest();
        let mut invalid = valid.clone();
        invalid.assets.push(Asset {
            path: "pages/index/index.wxml".into(),
            sha256: "c".repeat(64),
            mime: "text/plain".into(),
            size: 0,
        });
        assert!(invalid.validate().is_err());

        let mut legacy = manifest();
        legacy.app = AppInfo {
            app_json: "game.json".into(),
            entry_module: "game.js".into(),
        };
        assert!(!legacy.is_game());
    }

    fn wxs_manifest() -> ContainerManifestV1 {
        let mut m = manifest();
        m.view_scripts = vec![
            ViewScriptModule {
                id: "wxs:utils/helper.wxs".into(),
                sha256: "b".repeat(64),
                dependencies: vec!["wxs:utils/dep.wxs".into()],
            },
            ViewScriptModule {
                id: "wxs:utils/dep.wxs".into(),
                sha256: "c".repeat(64),
                dependencies: vec!["wxs:utils/helper.wxs".into()],
            },
            ViewScriptModule {
                id: "wxs:pages/index/index.wxml#inlineTools".into(),
                sha256: "d".repeat(64),
                dependencies: vec![],
            },
        ];
        m.templates.push(Template {
            id: "template:pages/index/index.wxml".into(),
            wxml_ast: format!("sha256:{}", "e".repeat(64)),
            bindings: vec![],
            wxs_modules: BTreeMap::from([
                ("tools".into(), "wxs:utils/helper.wxs".into()),
                (
                    "inlineTools".into(),
                    "wxs:pages/index/index.wxml#inlineTools".into(),
                ),
            ]),
        });
        m
    }

    fn compiled_manifest() -> ContainerManifestV1 {
        let mut m = wxs_manifest();
        m.view_compilation = Some(ViewCompilation {
            compiler: VIEW_COMPILER_NAME.into(),
            version: VIEW_COMPILER_VERSION.into(),
            abi: VIEW_COMPILER_ABI.into(),
            modules: m
                .view_scripts
                .iter()
                .map(|module| CompiledViewModule {
                    id: module.id.clone(),
                    source_sha256: module.sha256.clone(),
                    executable_sha256: "f".repeat(64),
                    helper: "__wcView1".into(),
                })
                .collect(),
            documents: vec![CompiledViewDocument {
                document_id: "pages/index/index.wxml".into(),
                wxml_ast: m.templates[0].wxml_ast.clone(),
                expressions: vec![CompiledViewExpression {
                    source: "tools.value.constructor".into(),
                    shorthand: false,
                    executable_sha256: "0".repeat(64),
                    helper: "__wcExpression1".into(),
                }],
            }],
        });
        m
    }

    #[test]
    fn compiled_view_wire_is_optional_and_strict_without_changing_original_sources() {
        let original = wxs_manifest();
        let legacy_json = serde_json::to_value(&original).unwrap();
        assert!(legacy_json.get("viewCompilation").is_none());
        assert_eq!(
            serde_json::from_value::<ContainerManifestV1>(legacy_json)
                .unwrap()
                .view_compilation,
            None
        );

        let mut compiled = compiled_manifest();
        assert_eq!(compiled.view_scripts, original.view_scripts);
        assert_eq!(compiled.templates, original.templates);
        compiled.refresh_integrity().unwrap();
        compiled.verify_integrity().unwrap();
        let json = serde_json::to_value(&compiled).unwrap();
        assert_eq!(
            json["viewCompilation"]["modules"][0]["sourceSha256"],
            original.view_scripts[0].sha256
        );
        assert_eq!(
            json["viewCompilation"]["documents"][0]["documentId"],
            "pages/index/index.wxml"
        );
        assert_eq!(
            serde_json::from_value::<ContainerManifestV1>(json.clone()).unwrap(),
            compiled
        );
        for pointer in [
            "/viewCompilation",
            "/viewCompilation/modules/0",
            "/viewCompilation/documents/0",
            "/viewCompilation/documents/0/expressions/0",
        ] {
            let mut invalid = json.clone();
            invalid
                .pointer_mut(pointer)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert("unknownExecutableField".into(), true.into());
            assert!(
                serde_json::from_value::<ContainerManifestV1>(invalid).is_err(),
                "{pointer}"
            );
        }
    }

    #[test]
    fn compiled_view_rejects_unknown_compilers_versions_and_incomplete_mappings() {
        type Mutation = fn(&mut ViewCompilation);
        let mutations: &[(&str, Mutation)] = &[
            ("compiler", |c| c.compiler = "other-compiler".into()),
            ("version", |c| c.version = "1.0.1".into()),
            ("abi", |c| c.abi = "1.1".into()),
            ("missing module", |c| {
                c.modules.pop();
            }),
            ("duplicate module", |c| c.modules.push(c.modules[0].clone())),
            ("undeclared module", |c| {
                c.modules[0].id = "wxs:undeclared.wxs".into();
            }),
            ("source mismatch", |c| {
                c.modules[0].source_sha256 = "0".repeat(64)
            }),
            ("invalid source hash", |c| {
                c.modules[0].source_sha256 = "bad".into()
            }),
            ("invalid executable hash", |c| {
                c.modules[0].executable_sha256 = "bad".into();
            }),
            ("missing document", |c| c.documents.clear()),
            ("duplicate document", |c| {
                c.documents.push(c.documents[0].clone());
            }),
            ("undeclared document", |c| {
                c.documents[0].document_id = "pages/other.wxml".into();
            }),
            ("noncanonical document", |c| {
                c.documents[0].document_id = "pages/./index/index.wxml".into();
            }),
            ("original AST mismatch", |c| {
                c.documents[0].wxml_ast = format!("sha256:{}", "a".repeat(64));
            }),
            ("empty expression", |c| {
                c.documents[0].expressions[0].source = " \n\t".into();
            }),
            ("invalid expression hash", |c| {
                c.documents[0].expressions[0].executable_sha256 = "bad".into();
            }),
        ];
        for (label, mutate) in mutations {
            let mut m = compiled_manifest();
            mutate(m.view_compilation.as_mut().unwrap());
            assert!(m.validate().is_err(), "{label}");
        }
        let mut no_sources = manifest();
        no_sources.view_compilation = Some(ViewCompilation {
            compiler: VIEW_COMPILER_NAME.into(),
            version: VIEW_COMPILER_VERSION.into(),
            abi: VIEW_COMPILER_ABI.into(),
            modules: Vec::new(),
            documents: Vec::new(),
        });
        assert!(no_sources.validate().is_ok());
    }

    #[test]
    fn compiled_view_expression_identity_includes_shorthand_and_document_scope() {
        let mut m = compiled_manifest();
        let c = m.view_compilation.as_mut().unwrap();
        let mut shorthand = c.documents[0].expressions[0].clone();
        shorthand.shorthand = true;
        c.documents[0].expressions.push(shorthand);
        let mut second_document = c.documents[0].clone();
        second_document.document_id = "shared/fragment.wxml".into();
        c.documents.push(second_document);
        m.templates.push(Template {
            id: "template:shared/fragment.wxml".into(),
            wxs_modules: BTreeMap::new(),
            ..m.templates[0].clone()
        });
        assert!(m.validate().is_ok());

        let c = m.view_compilation.as_mut().unwrap();
        let mut repeated_key = c.documents[0].expressions[0].clone();
        repeated_key.executable_sha256 = "1".repeat(64);
        repeated_key.helper = "__wcDifferentHelper".into();
        c.documents[0].expressions.push(repeated_key);
        assert!(matches!(
            m.validate(),
            Err(ManifestError::InvalidField {
                field: "viewCompilation.documents.expressions",
                ..
            })
        ));
    }

    #[test]
    fn compiled_view_helpers_reject_keywords_and_reserved_runtime_bindings() {
        for helper in [
            "",
            "1helper",
            "helper-name",
            "\u{e9}",
            "for",
            "await",
            "eval",
            "arguments",
            "require",
            "module",
            "exports",
            "undefined",
            "NaN",
            "Infinity",
            "getDate",
            "getRegExp",
            "$helper",
            "_helper1",
        ] {
            for expression in [false, true] {
                let mut m = compiled_manifest();
                let c = m.view_compilation.as_mut().unwrap();
                if expression {
                    c.documents[0].expressions[0].helper = helper.into();
                } else {
                    c.modules[0].helper = helper.into();
                }
                assert!(m.validate().is_err(), "{helper:?}, expression={expression}");
            }
        }
        for helper in ["__wc", "__wc_1", "__wcExpression1"] {
            let mut m = compiled_manifest();
            m.view_compilation.as_mut().unwrap().modules[0].helper = helper.into();
            assert!(m.validate().is_ok(), "{helper}");
        }
    }

    #[test]
    fn compiled_view_executable_hashes_and_abi_participate_in_integrity() {
        let mut m = compiled_manifest();
        m.refresh_integrity().unwrap();
        let root = m.integrity.root.clone();
        let c = m.view_compilation.as_mut().unwrap();
        c.modules[0].executable_sha256 = "1".repeat(64);
        assert_ne!(m.computed_integrity_root().unwrap(), root);
        assert!(m.verify_integrity().is_err());
        m.refresh_integrity().unwrap();
        m.verify_integrity().unwrap();
        let root = m.integrity.root.clone();
        m.view_compilation.as_mut().unwrap().documents[0].expressions[0].executable_sha256 =
            "2".repeat(64);
        assert_ne!(m.computed_integrity_root().unwrap(), root);
        assert!(m.verify_integrity().is_err());
        m.view_compilation.as_mut().unwrap().abi = "2.0".into();
        assert!(m.validate().is_err());
    }

    #[test]
    fn compiled_view_changes_restart_but_style_and_asset_updates_keep_the_session() {
        let original = compiled_manifest();
        let mut presentation = original.clone();
        presentation.styles.push(Style {
            id: "style:app.wxss".into(),
            wxss_ir: format!("sha256:{}", "3".repeat(64)),
            scope: StyleScope::App,
        });
        presentation.assets[0].sha256 = "4".repeat(64);
        assert!(original.can_replace_presentation_with(&presentation));

        type Mutation = fn(&mut ContainerManifestV1);
        let mutations: &[Mutation] = &[
            |m| m.view_compilation = None,
            |m| m.view_compilation.as_mut().unwrap().compiler = "other-compiler".into(),
            |m| m.view_compilation.as_mut().unwrap().version = "1.0.1".into(),
            |m| m.view_compilation.as_mut().unwrap().abi = "1.1".into(),
            |m| {
                m.view_compilation.as_mut().unwrap().modules[0].executable_sha256 = "5".repeat(64);
            },
            |m| m.view_compilation.as_mut().unwrap().modules[0].helper = "__wcNewHelper".into(),
            |m| {
                m.view_compilation.as_mut().unwrap().documents[0].expressions[0]
                    .executable_sha256 = "6".repeat(64);
            },
            |m| {
                m.view_compilation.as_mut().unwrap().documents[0].expressions[0].source =
                    "tools.changed.constructor".into();
            },
            |m| m.templates[0].wxml_ast = format!("sha256:{}", "7".repeat(64)),
        ];
        for mutate in mutations {
            let mut changed = original.clone();
            mutate(&mut changed);
            assert!(!original.can_replace_presentation_with(&changed));
            assert!(!changed.can_replace_presentation_with(&original));
        }
    }

    #[test]
    fn stateless_compiled_document_edits_keep_the_presentation_reload_contract() {
        let mut original = compiled_manifest();
        original.view_scripts.clear();
        for template in &mut original.templates {
            template.wxs_modules.clear();
        }
        let compilation = original.view_compilation.as_mut().unwrap();
        compilation.modules.clear();
        compilation.documents[0].expressions[0].source = "title.constructor".into();
        original.refresh_integrity().unwrap();
        original.verify_integrity().unwrap();

        let mut changed = original.clone();
        changed.templates[0].wxml_ast = format!("sha256:{}", "8".repeat(64));
        let document = &mut changed.view_compilation.as_mut().unwrap().documents[0];
        document.wxml_ast = changed.templates[0].wxml_ast.clone();
        document.expressions[0] = CompiledViewExpression {
            source: "message.constructor".into(),
            shorthand: false,
            executable_sha256: "9".repeat(64),
            helper: "__wcNextExpression".into(),
        };
        changed.refresh_integrity().unwrap();
        changed.verify_integrity().unwrap();
        assert!(original.can_replace_presentation_with(&changed));
        assert!(changed.can_replace_presentation_with(&original));

        let mut added = changed.clone();
        added.templates.push(Template {
            id: "template:shared/fragment.wxml".into(),
            ..changed.templates[0].clone()
        });
        let mut fragment = changed.view_compilation.as_ref().unwrap().documents[0].clone();
        fragment.document_id = "shared/fragment.wxml".into();
        added
            .view_compilation
            .as_mut()
            .unwrap()
            .documents
            .push(fragment);
        added.refresh_integrity().unwrap();
        added.verify_integrity().unwrap();
        assert!(original.can_replace_presentation_with(&added));
        assert!(added.can_replace_presentation_with(&original));

        // Changes in dialect identity are execution changes even without a
        // module-owned heap. Missing compilation is never a raw-source fallback.
        type Mutation = fn(&mut ContainerManifestV1);
        let mutations: &[Mutation] = &[
            |m| m.view_compilation = None,
            |m| m.view_compilation.as_mut().unwrap().compiler = "other-compiler".into(),
            |m| m.view_compilation.as_mut().unwrap().version = "1.0.1".into(),
            |m| m.view_compilation.as_mut().unwrap().abi = "1.1".into(),
        ];
        for mutate in mutations {
            let mut changed = original.clone();
            mutate(&mut changed);
            assert!(!original.can_replace_presentation_with(&changed));
            assert!(!changed.can_replace_presentation_with(&original));
        }
    }

    #[test]
    fn compiled_documents_still_restart_for_each_legacy_or_declared_wxs_state_marker() {
        for marker in 0..3 {
            let mut original = compiled_manifest();
            original.view_scripts.clear();
            original.templates[0].wxs_modules.clear();
            original.view_compilation.as_mut().unwrap().modules.clear();
            if marker < 2 {
                original.view_scripts.push(ViewScriptModule {
                    id: "wxs:state.wxs".into(),
                    sha256: "b".repeat(64),
                    dependencies: Vec::new(),
                });
                original
                    .view_compilation
                    .as_mut()
                    .unwrap()
                    .modules
                    .push(CompiledViewModule {
                        id: "wxs:state.wxs".into(),
                        source_sha256: "b".repeat(64),
                        executable_sha256: "c".repeat(64),
                        helper: "__wcState".into(),
                    });
            } else {
                original.assets.push(Asset {
                    path: "state.wxs".into(),
                    sha256: "b".repeat(64),
                    mime: "text/javascript".into(),
                    size: 1,
                });
            }
            if marker == 1 {
                original.templates[0]
                    .wxs_modules
                    .insert("state".into(), "wxs:state.wxs".into());
            }
            original.validate().unwrap();
            let mut changed = original.clone();
            let document = &mut changed.view_compilation.as_mut().unwrap().documents[0];
            document.expressions[0].executable_sha256 = "f".repeat(64);
            changed.validate().unwrap();
            assert!(
                !original.can_replace_presentation_with(&changed),
                "marker={marker}"
            );
            assert!(
                !changed.can_replace_presentation_with(&original),
                "marker={marker}"
            );
        }
    }

    #[test]
    fn view_scripts_have_a_complete_separate_graph_and_integrity_boundary() {
        let mut m = wxs_manifest();
        assert!(
            m.validate().is_ok(),
            "CommonJS WXS cycles are valid graph edges"
        );
        m.refresh_integrity().unwrap();
        let json = serde_json::to_value(&m).unwrap();
        assert_eq!(
            json["viewScripts"][2]["dependencies"],
            serde_json::json!([])
        );
        assert_eq!(
            json["templates"][0]["wxsModules"]["tools"],
            "wxs:utils/helper.wxs"
        );
        let decoded: ContainerManifestV1 = serde_json::from_value(json.clone()).unwrap();
        assert_eq!(decoded, m);
        assert!(decoded.verify_integrity().is_ok());
        m.view_scripts[0].sha256 = "f".repeat(64);
        assert!(
            m.verify_integrity().is_err(),
            "WXS content participates in the integrity root"
        );
        let mut missing_graph = json;
        missing_graph["viewScripts"][0]
            .as_object_mut()
            .unwrap()
            .remove("dependencies");
        assert!(serde_json::from_value::<ContainerManifestV1>(missing_graph).is_err());
        let old = serde_json::to_value(manifest()).unwrap();
        assert!(old.get("viewScripts").is_none());
        assert!(serde_json::from_value::<ContainerManifestV1>(old)
            .unwrap()
            .view_scripts
            .is_empty());
    }

    #[test]
    fn rejects_invalid_wxs_graph_hashes_and_appservice_mixing() {
        for target in [
            "wxs:missing.wxs",
            "module:app.js",
            "wxs:pages/index/index.wxml#inlineTools",
        ] {
            let mut m = wxs_manifest();
            m.view_scripts[0].dependencies = vec![target.into()];
            assert!(matches!(
                m.validate(),
                Err(ManifestError::InvalidField {
                    field: "viewScripts.dependencies",
                    ..
                })
            ));
        }
        let mut m = wxs_manifest();
        let duplicate = m.view_scripts[0].dependencies[0].clone();
        m.view_scripts[0].dependencies.push(duplicate);
        assert!(m.validate().is_err());
        let mut m = wxs_manifest();
        m.view_scripts[0].sha256 = "BAD".into();
        assert!(matches!(
            m.validate(),
            Err(ManifestError::InvalidHash { .. })
        ));
        let mut m = wxs_manifest();
        m.view_scripts.push(m.view_scripts[0].clone());
        assert!(matches!(m.validate(), Err(ManifestError::DuplicateId(_))));
        let mut m = wxs_manifest();
        m.assets[0].path = "utils/helper.wxs".into();
        assert!(matches!(
            m.validate(),
            Err(ManifestError::InvalidField {
                field: "assets",
                ..
            })
        ));
        let mut legacy = manifest();
        legacy.assets[0].path = "utils/helper.wxs".into();
        assert!(
            legacy.validate().is_ok(),
            "legacy v1 WXS asset metadata remains readable without implying execution support"
        );
        let mut m = wxs_manifest();
        m.modules.push(Module {
            id: "module:utils/helper.wxs".into(),
            sha256: "b".repeat(64),
            format: ModuleFormat::Commonjs,
            scope: ModuleScope::Page,
            dependencies: vec![],
        });
        assert!(matches!(
            m.validate(),
            Err(ManifestError::InvalidField {
                field: "modules",
                ..
            })
        ));
    }

    #[test]
    fn wxs_aliases_are_lexical_and_inline_sources_have_one_declaring_document() {
        for id in [
            "wxs:../bad.wxs",
            "wxs:a/../../bad.wxs",
            "wxs:/bad.wxs",
            "wxs:a\\bad.wxs",
            "wxs:a/./bad.wxs",
            "wxs:a.wxml#return",
            "wxs:a.wxs?query",
        ] {
            assert!(!valid_view_script_id(id), "{id}");
        }
        for alias in ["", "a.b", "1tools", "return", "a-b"] {
            let mut m = wxs_manifest();
            m.templates[0]
                .wxs_modules
                .insert(alias.into(), "wxs:utils/helper.wxs".into());
            assert!(matches!(
                m.validate(),
                Err(ManifestError::InvalidField {
                    field: "templates.wxsModules",
                    ..
                })
            ));
        }
        for target in [
            "wxs:missing.wxs",
            "module:app.js",
            "wxs:pages/other/index.wxml#inlineTools",
        ] {
            let mut m = wxs_manifest();
            m.templates[0]
                .wxs_modules
                .insert("tools".into(), target.into());
            assert!(m.validate().is_err());
        }
        let mut m = wxs_manifest();
        let inline = m.templates[0].wxs_modules.remove("inlineTools").unwrap();
        m.templates[0].wxs_modules.insert("renamed".into(), inline);
        assert!(m.validate().is_err());
        m.templates[0].wxs_modules.remove("renamed");
        assert!(matches!(
            m.validate(),
            Err(ManifestError::InvalidField {
                field: "viewScripts",
                ..
            })
        ));
        let mut m = wxs_manifest();
        m.templates.push(Template {
            id: "template:pages/other/index.wxml".into(),
            wxml_ast: format!("sha256:{}", "f".repeat(64)),
            bindings: vec![],
            wxs_modules: BTreeMap::from([("tools".into(), "wxs:utils/dep.wxs".into())]),
        });
        assert!(
            m.validate().is_ok(),
            "the same alias can belong to different documents"
        );
        let mut legacy = manifest();
        legacy.templates.push(Template {
            id: "template:page.wxml".into(),
            wxml_ast: format!("sha256:{}", "a".repeat(64)),
            bindings: vec![],
            wxs_modules: BTreeMap::new(),
        });
        assert!(serde_json::to_value(legacy).unwrap()["templates"][0]
            .get("wxsModules")
            .is_none());
    }

    #[test]
    fn integrity_round_trip() {
        let mut m = manifest();
        m.refresh_integrity().unwrap();
        assert!(m.verify_integrity().is_ok());
        m.app.entry_module = "other.js".into();
        assert!(m.verify_integrity().is_err());
    }

    #[test]
    fn schema_serializes_expected_keys() {
        let json = serde_json::to_value(manifest()).unwrap();
        assert_eq!(json["schemaVersion"], 1);
        assert!(json.get("compiler").is_some());
    }

    #[test]
    fn rejects_duplicate_ids_and_bad_hashes() {
        let mut m = manifest();
        m.routes.push(Route {
            id: "same".into(),
            path: "a".into(),
            kind: RouteKind::Page,
            config: None,
            entry_module: "a.js".into(),
        });
        m.templates.push(Template {
            id: "same".into(),
            wxml_ast: "{}".into(),
            bindings: vec![],
            wxs_modules: Default::default(),
        });
        assert!(matches!(m.validate(), Err(ManifestError::DuplicateId(_))));
        m.routes[0].id = "route:r".into();
        m.templates[0].id = "template:t".into();
        m.templates[0].wxml_ast = format!("sha256:{}", "a".repeat(64));
        m.assets[0].sha256 = "bad".into();
        assert!(matches!(
            m.validate(),
            Err(ManifestError::InvalidHash { .. })
        ));
    }

    #[test]
    fn accepts_global_runtime_capabilities() {
        let mut m = manifest();
        m.capabilities
            .insert("getCurrentPages".into(), CapabilitySupport::Partial);
        m.capabilities
            .insert("wx.canvas.draw".into(), CapabilitySupport::Partial);
        assert!(m.validate().is_ok());
        m.capabilities
            .insert("get-current-pages".into(), CapabilitySupport::Partial);
        assert!(matches!(
            m.validate(),
            Err(ManifestError::InvalidField {
                field: "capabilities",
                ..
            })
        ));
    }

    #[test]
    fn instance_capability_names_are_scoped_to_page_and_component_methods() {
        let mut m = manifest();
        for name in [
            "Page.selectComponent",
            "Page.selectAllComponents",
            "Component.selectComponent",
            "Component.selectAllComponents",
            "Component.selectOwnerComponent",
        ] {
            m.capabilities
                .insert(name.into(), CapabilitySupport::Partial);
        }
        assert!(m.validate().is_ok());
        for invalid in [
            "Other.selectComponent",
            "Page.",
            "Component.selectComponent.deep",
            "Page..selectComponent",
        ] {
            let mut invalid_manifest = m.clone();
            invalid_manifest
                .capabilities
                .insert(invalid.into(), CapabilitySupport::Partial);
            assert!(matches!(
                invalid_manifest.validate(),
                Err(ManifestError::InvalidField {
                    field: "capabilities",
                    ..
                })
            ));
        }
    }

    #[test]
    fn host_capability_names_accept_canonical_objects_components_and_extensions() {
        let mut m = manifest();
        let catalog: serde_json::Value = serde_json::from_str(include_str!(
            "../../container-runtime/src/host-api-catalog.json"
        ))
        .unwrap();
        for api in catalog["apis"].as_array().unwrap() {
            let name = api["name"].as_str().unwrap();
            assert!(
                valid_capability_name(name),
                "locked API catalog name rejected: {name}"
            );
        }
        for name in [
            "object:FileSystemManager.readFileSync",
            "object:CameraContext.takePhoto",
            "component:camera",
            "component:live-player",
            "component:button.open-type.getPhoneNumber",
            "weappContainer.identity.getState",
        ] {
            assert!(valid_capability_name(name), "{name}");
            m.capabilities
                .insert(name.into(), CapabilitySupport::Partial);
        }
        assert!(m.validate().is_ok());
        for name in [
            "object:FileSystemManager",
            "object:FileSystemManager.readFile.deep",
            "object:1Type.read",
            "object:FileSystemManager..read",
            "component:",
            "component:camera/../../private",
            "component:button..getPhoneNumber",
            "component:live--player",
            "weappContainer.",
            "weappContainer.identity..getState",
            "weappContainer.1identity.getState",
            "untrusted:camera",
        ] {
            assert!(!valid_capability_name(name), "{name}");
        }
    }
