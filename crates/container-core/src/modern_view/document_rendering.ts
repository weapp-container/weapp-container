  function prepareDocuments(inputDocuments) {
    if (!array(inputDocuments)) invalid("document program requires documents");
      const documents = new NativeMap(),
        expressions = new NativeMap(),
        definitions = new NativeMap();
      function compile(source, shorthand, document) {
        const localKey = (shorthand ? "data:" : "expr:") + source;
        let local = mapGet(expressions, document.documentId);
        if (!local) { local = new NativeMap(); mapSet(expressions, document.documentId, local); }
        if (mapHas(local, localKey)) return mapGet(local, localKey);
        let run;
        try {
          run = compileExpression(
            source,
            undefined,
            shorthand,
            document.documentId,
          );
        } catch (error) {
          if (weakHas(internalErrors, error)) throw error;
          if (error === null || typeof error !== "object" || getPrototype(error) !== nativeSyntaxErrorPrototype) throw error;
          fail(
            "ERR_VIEW_EXECUTION",
            "invalid WXML expression: " + staticErrorMessage(error),
          );
        }
        mapSet(local, localKey, run);
        return run;
      }
      function scanInterpolations(source, document) {
        {
          const __items4 = mustaches(source);
          for (let __index4 = 0; __index4 < __items4.length; __index4++) {
            const piece = __items4[__index4];
            if (own(piece, "expression"))
              compile(piece.expression, false, document);
          }
        }
      }
      function dataExpression(source) {
        const expression = directiveExpression(source);
        if (!expression)
          invalid("WXML template data expression cannot be empty");
        return expression;
      }
      function validateSourceOrigin(node, document) {
        if (
          node.lexicalOrigin !== undefined &&
          node.lexicalOrigin !== null &&
          (!record(node.lexicalOrigin) ||
            keys(node.lexicalOrigin).length !== 1 ||
            !documentId(node.lexicalOrigin.documentId) ||
            node.lexicalOrigin.documentId !== document.documentId)
        )
          invalid(
            "WXML source lexical origin disagrees with its declaring document",
          );
      }
      function validateNodes(nodes, depth, document, aliases) {
        if (!array(nodes) || depth > 128)
          invalid("invalid WXML nodes or maximum source depth exceeded");
        {
          const __items5 = nodes;
          for (let __index5 = 0; __index5 < __items5.length; __index5++) {
            const node = __items5[__index5];
            if (!record(node) || !nonempty(node.kind))
              invalid("invalid WXML node");
            validateSourceOrigin(node, document);
            if (node.kind === "comment") {
              if (typeof node.value !== "string")
                invalid("invalid WXML comment");
              continue;
            }
            if (node.kind === "text") {
              if (
                typeof node.value !== "string" ||
                !validBindings(node.bindings)
              )
                invalid("invalid WXML text");
              scanInterpolations(node.value, document);
              continue;
            }
            if (
              node.kind !== "element" ||
              !nonempty(node.tag) ||
              test(/\s/, node.tag) ||
              !stringMap(node.attrs) ||
              some(
                keys(node.attrs),
                (name) => !nonempty(name) || test(/\s/, name),
              ) ||
              !validBindings(node.bindings) ||
              (node.boundValues !== undefined && !record(node.boundValues)) ||
              (node.key !== undefined &&
                node.key !== null &&
                typeof node.key !== "string") ||
              (node.keyScope !== undefined &&
                node.keyScope !== null &&
                typeof node.keyScope !== "string") ||
              (node.sourceSite !== undefined &&
                node.sourceSite !== null &&
                typeof node.sourceSite !== "string") ||
              (node.directives !== undefined && !record(node.directives))
            )
              invalid("invalid WXML element");
            if (!array(node.children))
              invalid("WXML element requires children");
            if (node.tag === "wxs") {
              if (
                some(
                  node.children,
                  (child) =>
                    !record(child) ||
                    child.kind !== "text" ||
                    typeof child.value !== "string" ||
                    !validBindings(child.bindings),
                )
              )
                invalid("View declarations require raw text");
              {
                const __items6 = node.children;
                for (let __index6 = 0; __index6 < __items6.length; __index6++) {
                  const child = __items6[__index6];
                  validateSourceOrigin(child, document);
                }
              }
              const alias = node.attrs.module;
              if (
                !validAlias(alias) ||
                mapHas(aliases, alias) ||
                !own(document.bindings, alias)
              )
                invalid(
                  "invalid, duplicate or unbound modern View declaration",
                );
              mapSet(aliases, alias, true);
              continue;
            }
            const directives = normalizedDirectives(node);
            {
              const __items7 = list(
                "ifExpr",
                "elifExpr",
                "forExpr",
                "forItem",
                "forIndex",
                "forKey",
              );
              for (let __index7 = 0; __index7 < __items7.length; __index7++) {
                const name = __items7[__index7];
                if (
                  own(directives, name) &&
                  typeof directives[name] !== "string"
                )
                  invalid("invalid WXML directive");
              }
            }
            if (
              own(directives, "elseBranch") &&
              typeof directives.elseBranch !== "boolean"
            )
              invalid("invalid WXML else directive");
            if (own(directives, "events") && !stringMap(directives.events))
              invalid("invalid WXML event directives");
            if (
              (own(directives, "ifExpr") && own(directives, "elifExpr")) ||
              (directives.elseBranch &&
                (own(directives, "ifExpr") || own(directives, "elifExpr"))) ||
              (!own(directives, "forExpr") &&
                (own(directives, "forItem") || own(directives, "forIndex")))
            )
              invalid("inconsistent WXML control directives");
            {
              const __items8 = list("ifExpr", "elifExpr", "forExpr");
              for (let __index8 = 0; __index8 < __items8.length; __index8++) {
                const name = __items8[__index8];
                if (directives[name])
                  compile(directives[name], false, document);
              }
            }
            if (directives.forKey && includes(directives.forKey, "."))
              compile(directives.forKey, false, document);
            {
              const __items9 = keys(node.attrs);
              for (let __index9 = 0; __index9 < __items9.length; __index9++) {
                const name = __items9[__index9];
                if (
                  stringStartsWith(name, "wx:") ||
                  (node.boundValues && own(node.boundValues, name))
                )
                  continue;
                if (node.tag === "template" && name === "data")
                  compile(dataExpression(node.attrs[name]), true, document);
                else scanInterpolations(node.attrs[name], document);
              }
            }
            validateNodes(node.children, depth + 1, document, aliases);
          }
        }
      }
      // Register every document before resolving any relative import/include.
      {
        const __items10 = inputDocuments;
        for (let __index10 = 0; __index10 < __items10.length; __index10++) {
          const document = __items10[__index10];
          if (
            !record(document) ||
            !documentId(document.documentId) ||
            mapHas(documents, document.documentId) ||
            !record(document.ast) ||
            document.ast.version !== 1 ||
            !stringMap(document.bindings)
          )
            invalid("invalid or duplicate render document");
          validateBindings(document.bindings);
          if (document.compilation !== undefined)
            invalid("modern documents cannot use the WXS helper ABI");
          mapSet(documents, document.documentId, document);
        }
      }
      {
        const __items11 = inputDocuments;
        for (let __index11 = 0; __index11 < __items11.length; __index11++) {
          const document = __items11[__index11];
          validateNodes(document.ast.nodes, 0, document, new NativeMap());
        }
      }
      function collect(document, nodes, output, stack, declarationPass) {
        if (declarationPass) {
          {
            const __items12 = nodes;
            for (let __index12 = 0; __index12 < __items12.length; __index12++) {
              const node = __items12[__index12];
              if (node.kind !== "element" || node.tag === "wxs") continue;
              if (
                node.tag === "template" &&
                own(node.attrs, "name") &&
                stringTrim(node.attrs.name)
              ) {
                mapSet(
                  output,
                  node.attrs.name,
                  recordOf({ document, nodes: node.children }),
                );
              }
              collect(document, node.children, output, stack, true);
            }
          }
          return;
        }
        // Local declarations are visible even when their call precedes them.
        collect(document, nodes, output, stack, true);
        {
          const __items13 = nodes;
          for (let __index13 = 0; __index13 < __items13.length; __index13++) {
            const node = __items13[__index13];
            if (node.kind !== "element" || node.tag === "wxs") continue;
            if (node.tag === "import" || node.tag === "include") {
              if (!own(node.attrs, "src"))
                invalid("WXML " + node.tag + " requires src");
              const target = resolveDocument(
                document,
                node.attrs.src,
                documents,
              );
              const edge = node.tag + ":" + target;
              if (includes(stack, edge) || stack.length >= 32)
                invalid("WXML document dependency cycle or depth exceeded");
              collect(
                target,
                mapGet(documents, target).ast.nodes,
                output,
                appended(stack, edge),
                false,
              );
            }
            collect(document, node.children, output, stack, false);
          }
        }
      }
      {
        const __items14 = inputDocuments;
        for (let __index14 = 0; __index14 < __items14.length; __index14++) {
          const document = __items14[__index14];
          const names = new NativeMap();
          collect(
            document.documentId,
            document.ast.nodes,
            names,
            list(),
            false,
          );
          mapSet(definitions, document.documentId, names);
        }
      }
    const fingerprints = new NativeMap();
    for (let index = 0; index < inputDocuments.length; index++) {
      const document = inputDocuments[index];
      mapSet(fingerprints, document.documentId, jsonText(map(orderedKeys(document.bindings),
        alias => list(alias, document.bindings[alias]))));
    }
    return function renderTasks(inputTasks) {
      if (!array(inputTasks)) invalid("registered render requires tasks");
      const ids = new NativeMap(),
        pendingScopes = new NativeMap(),
        prepared = list();
      {
        const __items15 = inputTasks;
        for (let __index15 = 0; __index15 < __items15.length; __index15++) {
          const task = __items15[__index15];
          if (
            !record(task) ||
            !nonempty(task.taskId) ||
            !nonempty(task.scopeId) ||
            mapHas(ids, task.taskId) ||
            !mapHas(documents, task.documentId) ||
            !record(task.data)
          )
            invalid("invalid or duplicate render task");
          mapSet(ids, task.taskId, true);
          let scope =
            mapGet(scopes, task.scopeId) || mapGet(pendingScopes, task.scopeId);
          if (!scope) {
            scope = newScope();
            mapSet(pendingScopes, task.scopeId, scope);
          }
          {
            const __items16 = inputDocuments;
            for (let __index16 = 0; __index16 < __items16.length; __index16++) {
              const document = __items16[__index16];
              const fingerprint = mapGet(fingerprints, document.documentId);
              if (
                mapHas(scope.documents, document.documentId) &&
                mapGet(scope.documents, document.documentId) !== fingerprint
              )
                invalid("document bindings changed without module reload");
            }
          }
          push(prepared, recordOf({ task, scope }));
        }
      }
      // No stateful module runs before the entire input and graph are checked.
      {
        const __items17 = prepared;
        for (let __index17 = 0; __index17 < __items17.length; __index17++) {
          const item = __items17[__index17];
          mapSet(scopes, item.task.scopeId, item.scope);
          {
            const __items18 = inputDocuments;
            for (let __index18 = 0; __index18 < __items18.length; __index18++) {
              const document = __items18[__index18];
              mapSet(
                item.scope.documents,
                document.documentId,
                mapGet(fingerprints, document.documentId),
              );
            }
          }
        }
      }
      function jsonValue(scope, value) {
        function decode(tag) {
          switch (tag.type) {
            case "undefined":
            case "null":
              return null;
            case "bool":
            case "number":
            case "string":
              return tag.value;
            case "negativeZero":
              return 0;
            case "array":
              return map(tag.value, decode);
            case "object": {
              const result = create(null);
              {
                const __items19 = orderedKeys(tag.value);
                for (
                  let __index19 = 0;
                  __index19 < __items19.length;
                  __index19++
                ) {
                  const key = __items19[__index19];
                  if (tag.value[key].type !== "undefined")
                    result[key] = decode(tag.value[key]);
                }
              }
              return result;
            }
            default:
              unsupported(
                "non-finite WXML values cannot enter a JSON attribute",
              );
          }
        }
        return decode(scope.encoded(value));
      }
      function textValue(scope, value) {
        if (value === undefined || value === null) return "";
        if (typeof value === "number" && !finite(value))
          unsupported(
            "non-finite WXML expression result cannot enter render text",
          );
        if (
          typeof value === "string" ||
          typeof value === "boolean" ||
          typeof value === "number"
        )
          return NativeString(value);
        return jsonText(jsonValue(scope, value));
      }
      const results = list();
      {
        const __items20 = prepared;
        for (let __index20 = 0; __index20 < __items20.length; __index20++) {
          const item = __items20[__index20];
          const task = item.task,
            scope = item.scope;
          const tracer=bindingTracer(task.data), attributeSources=list();
          let lastSource=null;
          function expression(source,data,document,shorthand) {
            const definition=mapGet(documents,document), tracked=tracer.begin(data);let value;
            try {value=scope.raw(recordOf({data:tracked,documentId:document,bindings:definition.bindings,onExternalRead:()=>tracer.external()}),compile(source,shorthand,definition));}
            finally {lastSource=tracer.end(value);}
            return value;
          }
          function attributeSource(site,name,source) {push(attributeSources,recordOf({sourceSite:site,attribute:name,paths:source?source.paths:list(),directPath:source&&source.origin&&source.origin.path||null,supported:!!source&&source.supported}));}
          function interpolate(source, data, document) {
            let output = "";
            {
              const __items21 = mustaches(source);
              for (
                let __index21 = 0;
                __index21 < __items21.length;
                __index21++
              ) {
                const piece = __items21[__index21];
                output += own(piece, "literal")
                  ? piece.literal
                  : textValue(
                      scope,
                      expression(piece.expression, data, document, false),
                    );
              }
            }
            return output;
          }
          function enter(environment, edge, document) {
            if (
              includes(environment.stack, edge) ||
              environment.stack.length >= 32
            )
              invalid("WXML template/include cycle or depth exceeded");
            return recordOf({
              document,
              definitions: environment.definitions,
              stack: appended(environment.stack, edge),
            });
          }
          function stripControls(nodes) {
            {
              const __items22 = nodes;
              for (
                let __index22 = 0;
                __index22 < __items22.length;
                __index22++
              ) {
                const node = __items22[__index22];
                if (node.kind !== "element") continue;
                {
                  const __items23 = list(
                    "ifExpr",
                    "elifExpr",
                    "elseBranch",
                    "forExpr",
                    "forItem",
                    "forIndex",
                    "forKey",
                  );
                  for (
                    let __index23 = 0;
                    __index23 < __items23.length;
                    __index23++
                  ) {
                    const name = __items23[__index23];
                    delete node.directives[name];
                  }
                }
                stripControls(node.children);
              }
            }
            return nodes;
          }
          function nodes(source, data, environment, site, whitespace) {
            const output = list();
            let conditional = false,
              taken = false;
            for (let index = 0; index < source.length; index++) {
              const node = source[index],
                nextSite = sourceSite(site, "node", NativeString(index));
              const separator =
                node.kind === "comment" ||
                (node.kind === "text" && !stringTrim(node.value));
              if (separator || node.kind !== "element") {
                append(
                  output,
                  one(node, data, environment, nextSite, whitespace),
                );
                if (!separator) {
                  conditional = false;
                  taken = false;
                }
                continue;
              }
              const directives = normalizedDirectives(node);
              if (directives.forExpr) {
                conditional = false;
                taken = false;
                append(
                  output,
                  one(node, data, environment, nextSite, whitespace),
                );
                continue;
              }
              if (
                !directives.ifExpr &&
                !directives.elifExpr &&
                !directives.elseBranch
              ) {
                conditional = false;
                taken = false;
                append(
                  output,
                  one(node, data, environment, nextSite, whitespace),
                );
                continue;
              }
              if (directives.ifExpr) {
                conditional = true;
                taken = false;
              } else if (!conditional)
                invalid(
                  "wx:elif/wx:else must follow wx:if in the same sibling list",
                );
              if (taken) continue;
              if (directives.ifExpr || directives.elifExpr) {
                if (
                  !expression(
                    directives.ifExpr || directives.elifExpr,
                    data,
                    environment.document,
                    false,
                  )
                )
                  continue;
              }
              taken = true;
              append(
                output,
                one(node, data, environment, nextSite, whitespace),
              );
            }
            return output;
          }
          function one(node, data, environment, site, whitespace) {
            const document = environment.document;
            // Lexical document provenance is separate from source occurrence,
            // component configuration and the scope which owns a slot listener.
            // It never chooses expression bindings: environment.document does.
            const lexicalOrigin = recordOf({ documentId: document });
            if (node.kind === "comment")
              return list(
                recordOf({ kind: "comment", value: node.value, lexicalOrigin }),
              );
            if (node.kind === "text") {
              if (
                !whitespace &&
                !node.bindings.length &&
                !stringTrim(node.value) &&
                test(/[\r\n]/, node.value)
              )
                return list();
              const bindings = new NativeMap();
              {
                const __items24 = node.bindings;
                for (
                  let __index24 = 0;
                  __index24 < __items24.length;
                  __index24++
                ) {
                  const value = __items24[__index24];
                  mapSet(bindings, value, true);
                }
              }
              {
                const __items25 = mustaches(node.value);
                for (
                  let __index25 = 0;
                  __index25 < __items25.length;
                  __index25++
                ) {
                  const piece = __items25[__index25];
                  if (piece.expression)
                    mapSet(bindings, piece.expression, true);
                }
              }
              return list(
                recordOf({
                  kind: "text",
                  value: interpolate(node.value, data, document),
                  bindings: sort(mapKeys(bindings), compareKeys),
                  lexicalOrigin,
                }),
              );
            }
            if (node.tag === "wxs") return list();
            site = node.sourceSite || site;
            const directives = normalizedDirectives(node);
            if (directives.forExpr) {
              const collection = expression(
                  directives.forExpr,
                  data,
                  document,
                  false,
                ),
                entries = list();
              if (array(collection)) {
                for (let index = 0; index < collection.length; index++)
                  push(entries, list(index, collection[index]));
              } else if (record(collection)) {
                const __items26 = orderedKeys(collection);
                for (
                  let __index26 = 0;
                  __index26 < __items26.length;
                  __index26++
                ) {
                  const key = __items26[__index26];
                  push(entries, list(key, collection[key]));
                }
              }
              const output = list();
              {
                const __items27 = entries;
                for (
                  let __index27 = 0;
                  __index27 < __items27.length;
                  __index27++
                ) {
                  const entry = __items27[__index27];
                  const context = copyRecord(data);
                  context[directives.forItem || "item"] = entry[1];
                  context[directives.forIndex || "index"] = entry[0];
                  tracer.iteration(context,data,directives.forItem||"item",entry[1],directives.forIndex||"index",entry[0],collection);
                  const clean = copyRecord(directives);
                  {
                    const __items28 = list(
                      "forExpr",
                      "forItem",
                      "forIndex",
                      "forKey",
                    );
                    for (
                      let __index28 = 0;
                      __index28 < __items28.length;
                      __index28++
                    ) {
                      const name = __items28[__index28];
                      delete clean[name];
                    }
                  }
                  let key = null;
                  if (directives.forKey !== undefined) {
                    const name = directives.forKey;
                    let value;
                    if (name === "*this") value = entry[1];
                    else if (!includes(name, "."))
                      value =
                        record(entry[1]) && own(entry[1], name)
                          ? entry[1][name]
                          : null;
                    else value = expression(name, context, document, false);
                    key = textValue(scope, value);
                  }
                  const iteration = recordOf({
                    kind: "element",
                    tag: node.tag,
                    attrs: node.attrs,
                    bindings: node.bindings,
                    boundValues: node.boundValues || create(null),
                    directives: clean,
                    key,
                    keyScope: key === null ? null : site,
                    lexicalOrigin,
                    children: node.children,
                  });
                  // attrs still contain wx:for. Mark normalized control metadata
                  // as authoritative so the recursive pass cannot apply it twice.
                  const iterationSite = sourceSite(
                    site,
                    key === null ? "repeat-index" : "repeat-key",
                    key === null ? textValue(scope, entry[0]) : key,
                  );
                  append(
                    output,
                    nodes(
                      list(iteration),
                      context,
                      environment,
                      iterationSite,
                      whitespace,
                    ),
                  );
                }
              }
              return output;
            }
            let expanded = null;
            if (node.tag === "import" || node.tag === "include") {
              const target = resolveDocument(
                document,
                node.attrs.src,
                documents,
              );
              expanded =
                node.tag === "import"
                  ? list()
                  : nodes(
                      mapGet(documents, target).ast.nodes,
                      data,
                      enter(environment, "include:" + target, target),
                      sourceSite(site, "include", target),
                      whitespace,
                    );
            } else if (node.tag === "template") {
              if (own(node.attrs, "name")) expanded = list();
              else if (own(node.attrs, "is")) {
                const name = stringTrim(
                  interpolate(node.attrs.is, data, document),
                );
                const definition = mapGet(environment.definitions, name);
                if (!definition)
                  invalid("WXML template target not found: " + name);
                let context = data;
                if (own(node.attrs, "data")) {
                  const values = expression(
                    dataExpression(node.attrs.data),
                    data,
                    document,
                    true,
                  );
                  if (!record(values))
                    invalid("WXML template data must evaluate to an object");
                  context = copyRecord(data);
                  {
                    const __items29 = keys(values);
                    for (
                      let __index29 = 0;
                      __index29 < __items29.length;
                      __index29++
                    ) {
                      const key = __items29[__index29];
                      context[key] = values[key];
                    }
                  }
                  tracer.template(context,data,values,dataExpression(node.attrs.data),lastSource);
                }
                const edge = "template:" + definition.document + ":" + name;
                expanded = stripControls(
                  nodes(
                    definition.nodes,
                    context,
                    enter(environment, edge, definition.document),
                    sourceSite(site, "template", edge),
                    whitespace,
                  ),
                );
              }
            }
            if (expanded !== null) {
              if (
                node.key !== undefined &&
                node.key !== null &&
                expanded.length
              )
                return list(
                  recordOf({
                    kind: "element",
                    tag: "block",
                    attrs: create(null),
                    boundValues: create(null),
                    bindings: list(),
                    directives: create(null),
                    key: node.key,
                    keyScope: node.keyScope || null,
                    sourceSite: site,
                    lexicalOrigin,
                    children: expanded,
                  }),
                );
              return expanded;
            }
            const attrs = create(null),
              boundValues = create(null),
              bindings = new NativeMap();
            {
              const __items30 = node.bindings;
              for (
                let __index30 = 0;
                __index30 < __items30.length;
                __index30++
              ) {
                const binding = __items30[__index30];
                mapSet(bindings, binding, true);
              }
            }
            {
              const __items31 = orderedKeys(node.attrs);
              for (
                let __index31 = 0;
                __index31 < __items31.length;
                __index31++
              ) {
                const name = __items31[__index31];
                const source = node.attrs[name];
                if (stringStartsWith(name, "wx:")) attrs[name] = source;
                else if (node.boundValues && own(node.boundValues, name)) {
                  attrs[name] = source;
                  boundValues[name] = node.boundValues[name];
                  attributeSource(site,name,null);
                } else {
                  const pieces = mustaches(source);
                  if (pieces.length === 1 && own(pieces[0], "expression")) {
                    const value = expression(
                      pieces[0].expression,
                      data,
                      document,
                      false,
                    );
                    const sourceProvenance=lastSource;
                    const normalized = jsonValue(scope, value);
                    attributeSource(site,name,sourceProvenance);
                    attrs[name] =
                      value === undefined || value === null
                        ? ""
                        : typeof value === "object"
                          ? jsonText(normalized)
                          : textValue(scope, value);
                    boundValues[name] = normalized;
                  } else attrs[name] = interpolate(source, data, document);
                }
                {
                  const __items32 = mustaches(attrs[name], true);
                  for (
                    let __index32 = 0;
                    __index32 < __items32.length;
                    __index32++
                  ) {
                    const piece = __items32[__index32];
                    if (piece.expression)
                      mapSet(bindings, piece.expression, true);
                  }
                }
              }
            }
            return list(
              recordOf({
                kind: "element",
                tag: node.tag,
                attrs,
                boundValues,
                bindings: sort(mapKeys(bindings), compareKeys),
                directives,
                key: node.key === undefined ? null : node.key,
                keyScope: node.keyScope || null,
                sourceSite: site,
                lexicalOrigin,
                children: nodes(
                  node.children,
                  data,
                  environment,
                  site,
                  whitespace || node.tag === "text",
                ),
              }),
            );
          }
          const environment = recordOf({
            document: task.documentId,
            definitions: mapGet(definitions, task.documentId),
            stack: list(),
          });
          push(
            results,
            recordOf({
              taskId: task.taskId,
              attributeSources,
              ast: recordOf({
                version: 1,
                nodes: nodes(
                  mapGet(documents, task.documentId).ast.nodes,
                  task.data,
                  environment,
                  sourceSite("", "document", task.documentId),
                  false,
                ),
              }),
            }),
          );
        }
      }
      return recordOf({ ok: true, results });
    };
  }
  function render(input) {
    try {
      if (!record(input) || !array(input.documents) || !array(input.tasks))
        invalid("render batch requires documents and tasks");
      return prepareDocuments(input.documents)(input.tasks);
    } catch (error) { return replyError(error); }
  }
  function registerDocuments(input) {
    try {
      if (!record(input) || !nonempty(input.programId))
        invalid("document registration requires an opaque program id");
      const candidate = prepareDocuments(input.documents);
      registeredDocuments = recordOf({programId: input.programId, render: candidate});
      return recordOf({ok: true, programId: input.programId});
    } catch (error) { return registrationError(error); }
  }
  function renderRegistered(input) {
    try {
      if (!record(input) || !registeredDocuments || input.programId !== registeredDocuments.programId)
        invalid("document program is stale or unavailable");
      return registeredDocuments.render(input.tasks);
    } catch (error) { return replyError(error); }
  }

  function releaseScopes(input) {
    if (!array(input)) invalid("scope release batch must be an array");
    const ids = new NativeMap();
    for (let index = 0; index < input.length; index++) {
      const id = input[index];
      if (!nonempty(id) || mapHas(ids, id))
        invalid("invalid or duplicate scope release");
      mapSet(ids, id, true);
    }
    for (let index = 0; index < input.length; index++)
      mapDelete(scopes, input[index]);
    return recordOf({ ok: true });
  }
  define(root, "__weappContainer_view_load", {
    value: (input) => guarded(load, input),
    writable: false,
    configurable: false,
  });
  define(root, "__weappContainer_view_evaluate", {
    value: (input) => guarded(evaluate, input),
    writable: false,
    configurable: false,
  });
  define(root, "__weappContainer_view_register_documents", {
    value: input => staticErrorIsolation(() => guarded(registerDocuments, input, true)), writable: false, configurable: false,
  });
  define(root, "__weappContainer_view_render_registered", {
    value: input => guarded(renderRegistered, input), writable: false, configurable: false,
  });
  define(root, "__weappContainer_view_render", {
    value: (input) => guarded(render, input),
    writable: false,
    configurable: false,
  });
  define(root, "__weappContainer_view_release_scopes", {
    value: (input) => guarded(releaseScopes, input),
    writable: false,
    configurable: false,
  });
})();
