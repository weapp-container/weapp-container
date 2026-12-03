    use super::*;
    use container_core::ViewExecutionBudget;
    use container_ir::{evaluate_wxml, parse_wxml};

    fn work_session(templates: &BTreeMap<String, WxmlAst>) -> Session {
        let mut manifest = ContainerManifestV1::default();
        manifest.compiler.commit = "render-work-fixture".into();
        manifest.app.app_json = "app.json".into();
        manifest.app.entry_module = "app.js".into();
        manifest.templates = templates
            .iter()
            .map(|(id, ast)| container_ir::Template {
                id: id.clone(),
                wxml_ast: format!(
                    "sha256:{}",
                    container_ir::hex_digest(&ast.canonical_json().unwrap())
                ),
                bindings: Vec::new(),
                wxs_modules: BTreeMap::new(),
            })
            .collect();
        let session = Session::new(manifest, SessionConfig::default()).unwrap();
        session
            .view_execution
            .borrow_mut()
            .prepare_modules(
                &session.manifest,
                &BTreeMap::new(),
                &ViewExecutionBudget::default(),
            )
            .unwrap();
        session
    }

    #[test]
    fn final_retirement_clears_standalone_work_and_componentless_page_ownership() {
        let mut session = work_session(&BTreeMap::new());
        session
            .standalone_render_work
            .evaluate("standalone:fixture", "fixture.wxml", &json!({}), || {
                Ok(parse_wxml("<view/>").unwrap())
            })
            .unwrap();
        assert_eq!(session.standalone_render_work.scope_ids().len(), 1);
        session.view_execution.borrow_mut().inject_fault_for_test(
            container_core::ViewEngineError::new(
                container_core::ViewEngineErrorCode::Timeout,
                "interrupted standalone View",
            ),
        );
        let fault = session.view_execution.borrow().fault();
        assert!(session.dispose_page_components(PageId(99)).is_err());
        session.retire_page_components(PageId(99)).unwrap();
        session.retire_standalone_view_scopes().unwrap();
        assert!(session.standalone_render_work.scope_ids().is_empty());
        assert_eq!(session.view_execution.borrow().fault(), fault);
    }

    #[test]
    fn external_presentation_defers_ready_for_componentless_pages() {
        let mut session = work_session(&BTreeMap::new());
        let page = PageId(42);
        assert!(!session.defer_component_page_ready(page, 1));
        assert!(!session.component_pages.contains_key(&page));
        session.component_pages.insert(page, ManagedPage::default());
        assert!(!session.defer_component_page_ready(page, 1));
        assert!(session.component_pages[&page].pending_page_ready.is_none());

        session
            .skia_backend
            .renderer
            .ensure_mut()
            .configure_page_render_mode(container_render_skia::PageRenderMode::ExternalFrame)
            .unwrap();
        session.component_pages.remove(&page);
        assert!(session.defer_component_page_ready(page, 1));
        assert_eq!(session.component_pages[&page].pending_page_ready, Some(1));
        assert!(session.component_pages[&page].instances.is_empty());
        assert!(session.defer_component_page_ready(page, 2));
        assert_eq!(session.component_pages[&page].pending_page_ready, Some(2));
    }

    #[test]
    fn prepared_page_and_component_share_an_epoch_and_preview_cannot_replace_live_work() {
        let template = "template:pages/index/index.wxml";
        let source = parse_wxml("<text>{{title}}</text>").unwrap();
        let mut templates = BTreeMap::from([(template.into(), source.clone())]);
        let mut session = work_session(&templates);
        let page = PageId(1);
        let data = json!({"title":"prepared"});
        let prepared = session
            .evaluate_page_template(page, template, &source, &data, &templates)
            .unwrap();
        let mut frontier = session.clone_page_render_work(page, &templates).unwrap();
        frontier
            .evaluate("page:1/component:child", "child.wxml", &json!({}), || {
                Ok(parse_wxml("<view/>").unwrap())
            })
            .unwrap();
        session.commit_page_render_work(page, frontier);
        assert_eq!(
            session
                .evaluate_page_template(page, template, &source, &data, &templates)
                .unwrap(),
            prepared
        );
        assert_eq!(
            session.component_pages[&page]
                .render_work
                .completed_evaluations(),
            2
        );

        let candidate_source = parse_wxml("<text>candidate:{{title}}</text>").unwrap();
        templates.insert(template.into(), candidate_source.clone());
        let candidate = work_session(&templates);
        let preview = candidate
            .preview_page_template(
                &session,
                page,
                template,
                &candidate_source,
                &data,
                &templates,
            )
            .unwrap();
        assert_ne!(preview, prepared);
        assert_eq!(
            session.component_pages[&page]
                .render_work
                .completed_evaluations(),
            2
        );
        let mut live_work = session.component_pages[&page].render_work.clone();
        assert!(matches!(
            live_work.read("page:1/component:child", "child.wxml", &json!({})),
            render_work::RenderRead::Ready(Ok(_))
        ));
    }

    #[test]
    fn component_frontiers_reuse_data_but_not_historical_a_b_a_results() {
        let page_template = "template:pages/index/index.wxml";
        let component_template = "template:components/card/index.wxml";
        let module = "module:components/card/index.js";
        let page_source = parse_wxml("<card><text>{{title}}</text></card>").unwrap();
        let component_source = parse_wxml("<view><slot/><text>{{count}}</text></view>").unwrap();
        let templates = BTreeMap::from([
            (page_template.into(), page_source.clone()),
            (component_template.into(), component_source),
        ]);
        let evaluated_page = evaluate_wxml(&page_source, &json!({"title":"parent"})).unwrap();
        let mut session = work_session(&templates);
        session.manifest.modules.push(container_ir::Module {
            id: module.into(),
            sha256: "0".repeat(64),
            format: ModuleFormat::Commonjs,
            scope: container_ir::ModuleScope::Component,
            dependencies: Vec::new(),
        });
        session.manifest.components.push(container_ir::Component {
            id: "components:page".into(),
            owner: "pages/index/index.json".into(),
            using_components: BTreeMap::from([("card".into(), "/components/card/index".into())]),
            multiple_slots: None,
        });
        session.loaded_modules.insert(
            module.into(),
            LoadedModule {
                module_id: ModuleId(1),
                sha256: "0".repeat(64),
                format: ModuleFormat::Commonjs,
                // This render-only fixture installs a factory mapping; it
                // does not execute a native module-evaluation task.
                evaluated: false,
            },
        );
        let mut work = RenderWork::default();
        work.begin_program(render_program_fingerprint(&session.manifest, &templates).unwrap());
        let mut specs = Vec::new();
        session
            .expand_owned_components(
                own_nodes(&evaluated_page.nodes, page_template, None),
                "page:1",
                None,
                "",
                &templates,
                ComponentExpansion::Managed {
                    snapshots: &BTreeMap::new(),
                    prepared_bindings: &BTreeMap::new(),
                },
                &mut work,
                &mut specs,
                0,
            )
            .unwrap();
        let scope = specs[0]["scopeId"].as_str().unwrap().to_owned();
        let prepared_bindings = BTreeMap::from([(scope.clone(), specs[0]["properties"].clone())]);
        for (count, attached, expected) in [(1, false, 1), (1, true, 1), (2, true, 2), (1, true, 3)]
        {
            let snapshots = BTreeMap::from([(
                scope.clone(),
                json!({"data":{"count":count},"created":true,"attached":attached,"lifecycle":["created","attached"]}),
            )]);
            let mut next_specs = Vec::new();
            let owned = session
                .expand_owned_components(
                    own_nodes(&evaluated_page.nodes, page_template, None),
                    "page:1",
                    None,
                    "",
                    &templates,
                    ComponentExpansion::Managed {
                        snapshots: &snapshots,
                        prepared_bindings: &prepared_bindings,
                    },
                    &mut work,
                    &mut next_specs,
                    0,
                )
                .unwrap();
            assert_eq!(work.completed_evaluations(), expected);
            assert_eq!(next_specs, specs);
            let events = collect_event_nodes(&owned).unwrap();
            assert!(events.iter().any(|event| event["ownerScopeId"].is_null()));
            assert!(events.iter().any(|event| event["ownerScopeId"] == scope));
        }
        work.release_scopes(std::slice::from_ref(&scope));
        assert!(matches!(
            work.read(&scope, component_template, &json!({"count":1})),
            render_work::RenderRead::Pending(_)
        ));
    }

    #[test]
    fn program_fingerprint_tracks_imported_documents_and_bindings_but_excludes_styles() {
        let mut manifest = ContainerManifestV1::default();
        let mut templates = BTreeMap::from([
            (
                "page.wxml".into(),
                parse_wxml("<include src=\"shared.wxml\"/>").unwrap(),
            ),
            (
                "shared.wxml".into(),
                parse_wxml("<text>first</text>").unwrap(),
            ),
        ]);
        let initial = render_program_fingerprint(&manifest, &templates).unwrap();
        manifest.styles.push(container_ir::Style {
            id: "style:app.wxss".into(),
            wxss_ir: format!("sha256:{}", "0".repeat(64)),
            scope: container_ir::StyleScope::App,
        });
        assert_eq!(
            render_program_fingerprint(&manifest, &templates).unwrap(),
            initial
        );
        templates.insert(
            "shared.wxml".into(),
            parse_wxml("<text>second</text>").unwrap(),
        );
        let changed_document = render_program_fingerprint(&manifest, &templates).unwrap();
        assert_ne!(changed_document, initial);
        manifest.templates.push(container_ir::Template {
            id: "page.wxml".into(),
            wxml_ast: format!("sha256:{}", "0".repeat(64)),
            bindings: Vec::new(),
            wxs_modules: BTreeMap::from([("format".into(), "view-script:format.wxs".into())]),
        });
        assert_ne!(
            render_program_fingerprint(&manifest, &templates).unwrap(),
            changed_document
        );
    }

    fn evaluated_nodes(source: &str, data: Value, owner: Option<&str>) -> Vec<OwnedNode> {
        let ast = evaluate_wxml(&parse_wxml(source).unwrap(), &data).unwrap();
        own_nodes(&ast.nodes, "template:pages/index/index.wxml", owner)
    }

    #[test]
    fn flattened_ownership_keeps_resolved_component_and_owner_documents() {
        let mut nodes = evaluated_nodes(
            "<card><text>slot</text></card>",
            json!({}),
            Some("declaring-owner"),
        );
        nodes[0].component_scope = Some("mounted-child".into());
        nodes[0].component_document = Some("template:components/child/index.wxml".into());
        if let WxmlNode::Element { lexical_origin, .. } = &mut nodes[0].node {
            *lexical_origin = Some(
                container_ir::WxmlLexicalOrigin::from_document("shared/included.wxml").unwrap(),
            );
        }
        let mut ownership = BTreeMap::new();
        flatten(nodes, "", &mut ownership);
        assert_eq!(ownership["0"].template, "shared/included.wxml");
        assert_eq!(
            ownership["0"].component_document.as_deref(),
            Some("template:components/child/index.wxml")
        );
        assert_eq!(
            ownership["0"].event_owner_document.as_deref(),
            Some("template:pages/index/index.wxml")
        );
        assert_eq!(
            ownership["0.0"].event_owner.as_deref(),
            Some("declaring-owner")
        );
        assert_eq!(
            ownership["0.0"].event_owner_document.as_deref(),
            Some("template:pages/index/index.wxml")
        );
        assert!(ownership["0.0"].component_document.is_none());
    }

    #[test]
    fn composed_event_nodes_preserve_physical_parents_attributes_and_typed_metadata() {
        let mut nodes = evaluated_nodes(concat!(
            "<view id=\"root\" data-user-id=\"{{user}}\" mark:ready=\"{{ready}}\" mark-source=\"raw\" bind:custom=\"receive\">",
            "<!-- comment --><block><view id=\"middle\" data-count=\"{{count}}\"><text id=\"leaf\">text</text></view></block></view>",
            "<image id=\"other\"/>"
        ),json!({"user":{"id":7},"ready":true,"count":3}),None);
        nodes[0].component_scope = Some("outer".into());
        nodes[0].children[1].children[0].owner = Some("outer".into());
        nodes[0].children[1].children[0].component_scope = Some("inner".into());
        nodes[0].children[1].children[0].children[0].owner = Some("inner".into());
        let events = collect_event_nodes(&nodes).unwrap();
        assert_eq!(events.len(), 4);
        assert_eq!(events[0]["key"], "event:0");
        assert!(events[0]["parentKey"].is_null());
        assert!(events[0]["ownerScopeId"].is_null());
        assert_eq!(events[0]["componentScopeId"], "outer");
        assert_eq!(events[0]["dataset"], json!({"userId":{"id":7}}));
        assert_eq!(events[0]["mark"], json!({"ready":true,"source":"raw"}));
        assert_eq!(events[0]["attributes"]["bind:custom"], "receive");
        assert_eq!(events[1]["key"], "event:0.1.0");
        assert_eq!(events[1]["parentKey"], "event:0");
        assert_eq!(events[1]["ownerScopeId"], "outer");
        assert_eq!(events[1]["componentScopeId"], "inner");
        assert_eq!(events[1]["dataset"]["count"].as_f64(), Some(3.0));
        assert_eq!(events[2]["parentKey"], events[1]["key"]);
        assert_eq!(events[2]["ownerScopeId"], "inner");
        assert_eq!(events[3]["key"], "event:1");
        assert!(events[3]["parentKey"].is_null());
    }

    #[test]
    fn event_keys_match_render_ownership_and_survive_keyed_reordering() {
        let source = "<view><view wx:for=\"{{items}}\" wx:key=\"id\" id=\"{{item.id}}\"/></view>";
        let identity_map = |items| {
            let nodes = evaluated_nodes(source, json!({"items":items}), None);
            let events = collect_event_nodes(&nodes).unwrap();
            let mut ownership = BTreeMap::new();
            flatten(nodes, "", &mut ownership);
            for event in &events {
                let key = event["key"].as_str().unwrap();
                assert!(ownership.contains_key(key.strip_prefix("event:").unwrap()));
            }
            events
                .into_iter()
                .map(|event| (event["attributes"]["id"].clone(), event["key"].clone()))
                .collect::<Vec<_>>()
        };
        let initial = identity_map(json!([{"id":"a"},{"id":"b"}]));
        let reordered = identity_map(json!([{"id":"b"},{"id":"a"}]));
        assert_eq!(initial[1], reordered[2]);
        assert_eq!(initial[2], reordered[1]);
        assert_ne!(initial[1].1, initial[2].1);
    }

    #[test]
    fn projected_slot_event_parent_follows_composition_and_listener_owner_follows_declaration() {
        let light = evaluated_nodes(
            "<view id=\"light\" data-value=\"{{value}}\" bind:custom=\"pageHandler\"/>",
            json!({"value":false}),
            None,
        );
        let component = evaluated_nodes(
            "<view id=\"inside\"><slot/></view>",
            json!({}),
            Some("host"),
        );
        let projected = project_slots(component, &light, false);
        let events = collect_event_nodes(&projected).unwrap();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["ownerScopeId"], "host");
        assert_eq!(events[1]["parentKey"], events[0]["key"]);
        assert!(events[1]["ownerScopeId"].is_null());
        assert_eq!(events[1]["dataset"]["value"], false);
        assert_eq!(events[1]["attributes"]["bind:custom"], "pageHandler");
    }

    #[test]
    fn event_only_binding_changes_are_not_hidden_by_unchanged_component_selection() {
        let first=evaluated_nodes("<view id=\"same\" data-value=\"{{value}}\" mark:state=\"{{value}}\" bind:custom=\"{{handler}}\"/>",json!({"value":1,"handler":"first"}),None);
        let next=evaluated_nodes("<view id=\"same\" data-value=\"{{value}}\" mark:state=\"{{value}}\" bind:custom=\"{{handler}}\"/>",json!({"value":2,"handler":"next"}),None);
        assert_eq!(
            collect_selection_nodes(&first, &mut []),
            collect_selection_nodes(&next, &mut [])
        );
        assert_ne!(
            collect_event_nodes(&first).unwrap(),
            collect_event_nodes(&next).unwrap()
        );
    }

    #[test]
    fn component_ownership_uses_typed_parents_and_releases_only_confirmed_scopes() {
        let mut graph = ManagedPage::default();
        graph
            .lease_frontier(&[
                json!({"scopeId":"long-parent","parentScopeId":null}),
                json!({"scopeId":"s","parentScopeId":null}),
            ])
            .unwrap();
        graph.instances = vec![json!({"scopeId":"long-parent"}), json!({"scopeId":"s"})];
        graph
            .lease_frontier(&[
                json!({"scopeId":"long-parent","parentScopeId":null}),
                json!({"scopeId":"i","parentScopeId":"long-parent"}),
                json!({"scopeId":"s","parentScopeId":null}),
            ])
            .unwrap();
        assert_eq!(graph.scope_leases, ["long-parent", "s", "i"]);
        assert_eq!(
            graph
                .ordered_scopes(graph.scope_leases.iter().cloned())
                .unwrap(),
            ["long-parent", "i", "s"]
        );
        assert_eq!(
            graph.ordered_scopes(["s".into(), "i".into()]).unwrap(),
            ["i", "s"]
        );
        graph.release_scope_leases(&["i".into()]);
        assert_eq!(graph.scope_leases, ["long-parent", "s"]);
        assert!(!graph.scope_parents.contains_key("i"));
        assert_eq!(graph.scope_frontier, ["long-parent", "s"]);
    }

    #[test]
    fn component_ownership_rejects_missing_parents_and_cycles_explicitly() {
        let mut missing = ManagedPage::default();
        let error = missing
            .lease_frontier(&[json!({"scopeId":"child","parentScopeId":"missing"})])
            .unwrap_err();
        assert!(error.message.contains("parent is unavailable"));
        let mut cyclic = ManagedPage::default();
        let error = cyclic
            .lease_frontier(&[
                json!({"scopeId":"a","parentScopeId":"b"}),
                json!({"scopeId":"b","parentScopeId":"a"}),
            ])
            .unwrap_err();
        assert!(error.message.contains("contains a cycle"));
    }
