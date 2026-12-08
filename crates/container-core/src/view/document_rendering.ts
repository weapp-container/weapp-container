  function prepareDocuments(inputDocuments) {
    if (!array(inputDocuments)) invalid("document program requires documents");
      const documents = new NativeMap(), expressions = new NativeMap(), definitions = new NativeMap();
      const compiledDocuments = new NativeMap();
      function compile(source, shorthand, document) {
        const localKey = (shorthand ? 'data:' : 'expr:') + source;
        let local = mapGet(expressions, document.documentId);
        if (!local) { local = new NativeMap(); mapSet(expressions, document.documentId, local); }
        if (mapHas(local, localKey)) return mapGet(local, localKey);
        let run;
        try {
          const compiled = mapGet(compiledDocuments, document.documentId);
          if (compiled) {
            if (!mapHas(compiled, localKey)) invalid('missing compiled WXML expression in ' + document.documentId);
            run = mapGet(compiled, localKey);
          } else run = compileExpression(source, undefined, shorthand, document.documentId);
        }
        catch (error) {
          if (weakHas(internalErrors, error)) throw error;
          if (error === null || typeof error !== 'object' || getPrototype(error) !== nativeSyntaxErrorPrototype) throw error;
          fail('ERR_VIEW_EXECUTION', 'invalid WXML expression: ' + staticErrorMessage(error));
        }
        mapSet(local, localKey, run);
        return run;
      }
      function scanInterpolations(source, document) {
        for (const piece of mustaches(source)) if (own(piece, 'expression')) compile(piece.expression, false, document);
      }
      function dataExpression(source) {
        const expression = directiveExpression(source);
        if (!expression) invalid('WXML template data expression cannot be empty');
        return expression;
      }
      function validateSourceOrigin(node, document) {
        if (node.lexicalOrigin !== undefined && node.lexicalOrigin !== null
              && (!record(node.lexicalOrigin) || keys(node.lexicalOrigin).length !== 1
                || !documentId(node.lexicalOrigin.documentId)
                || node.lexicalOrigin.documentId !== document.documentId)) invalid('WXML source lexical origin disagrees with its declaring document');
      }
      function validateNodes(nodes, depth, document, aliases) {
        if (!array(nodes) || depth > 128) invalid('invalid WXML nodes or maximum source depth exceeded');
        for (const node of nodes) {
          if (!record(node) || !nonempty(node.kind)) invalid('invalid WXML node');
          validateSourceOrigin(node, document);
          if (node.kind === 'comment') {
            if (typeof node.value !== 'string') invalid('invalid WXML comment');
            continue;
          }
          if (node.kind === 'text') {
            if (typeof node.value !== 'string' || !validBindings(node.bindings)) invalid('invalid WXML text');
            scanInterpolations(node.value, document); continue;
          }
          if (node.kind !== 'element' || !nonempty(node.tag) || /\s/.test(node.tag) || !stringMap(node.attrs)
            || keys(node.attrs).some(name => !nonempty(name) || /\s/.test(name)) || !validBindings(node.bindings)
            || (node.boundValues !== undefined && !record(node.boundValues))
            || (node.key !== undefined && node.key !== null && typeof node.key !== 'string')
            || (node.keyScope !== undefined && node.keyScope !== null && typeof node.keyScope !== 'string')
            || (node.sourceSite !== undefined && node.sourceSite !== null && typeof node.sourceSite !== 'string')
            || (node.directives !== undefined && !record(node.directives))) invalid('invalid WXML element');
          if (!array(node.children)) invalid('WXML element requires children');
          if (node.tag === 'wxs') {
            if (node.children.some(child => !record(child) || child.kind !== 'text' || typeof child.value !== 'string'
              || !validBindings(child.bindings))) {
              invalid('WXS declarations require raw text');
            }
            for (const child of node.children) validateSourceOrigin(child, document);
            const alias = node.attrs.module;
            if (!validAlias(alias) || mapHas(aliases, alias) || !own(document.bindings, alias)) invalid('invalid, duplicate or unbound WXS declaration');
            mapSet(aliases, alias, true);
            const source = node.children.map(child => child.value).join('');
            if (own(node.attrs, 'src')) {
              if (source.trim() || document.bindings[alias] !== resolveWxsDeclaration(document.documentId, node.attrs.src)) {
                invalid('external WXS declaration disagrees with its binding');
              }
            } else {
              const target = 'wxs:' + document.documentId + '#' + alias;
              if (document.bindings[alias] !== target || mapGet(modules, target).source !== source) {
                invalid('inline WXS declaration disagrees with its verified module');
              }
            }
            continue;
          }
          const directives = normalizedDirectives(node);
          for (const name of ['ifExpr', 'elifExpr', 'forExpr', 'forItem', 'forIndex', 'forKey']) {
            if (own(directives, name) && typeof directives[name] !== 'string') invalid('invalid WXML directive');
          }
          if (own(directives, 'elseBranch') && typeof directives.elseBranch !== 'boolean') invalid('invalid WXML else directive');
          if (own(directives, 'events') && !stringMap(directives.events)) invalid('invalid WXML event directives');
          if ((own(directives, 'ifExpr') && own(directives, 'elifExpr'))
            || (directives.elseBranch && (own(directives, 'ifExpr') || own(directives, 'elifExpr')))
            || (!own(directives, 'forExpr') && (own(directives, 'forItem') || own(directives, 'forIndex')))) invalid('inconsistent WXML control directives');
          for (const name of ['ifExpr', 'elifExpr', 'forExpr']) if (directives[name]) compile(directives[name], false, document);
          if (directives.forKey && directives.forKey.includes('.')) compile(directives.forKey, false, document);
          for (const name of keys(node.attrs)) {
            if (name.startsWith('wx:') || (node.boundValues && own(node.boundValues, name))) continue;
            if (node.tag === 'template' && name === 'data') compile(dataExpression(node.attrs[name]), true, document);
            else scanInterpolations(node.attrs[name], document);
          }
          validateNodes(node.children, depth + 1, document, aliases);
        }
      }
      // Register every document before resolving any relative import/include.
      for (const document of inputDocuments) {
        if (!record(document) || !documentId(document.documentId) || mapHas(documents, document.documentId)
          || !record(document.ast) || document.ast.version !== 1 || !stringMap(document.bindings)) invalid('invalid or duplicate render document');
        for (const alias of keys(document.bindings)) {
          const target = document.bindings[alias];
          if (!validAlias(alias) || !mapHas(modules, target)
            || (target.includes('#') && target !== 'wxs:' + document.documentId + '#' + alias)) invalid('invalid render document WXS binding');
        }
        if (document.compilation !== undefined) {
          if (!array(document.compilation)) invalid('invalid compiled WXML expression registry');
          const compiled = new NativeMap();
          for (const item of document.compilation) {
            if (!record(item) || !nonempty(item.source) || typeof item.shorthand !== 'boolean') invalid('invalid compiled WXML expression');
            const key = (item.shorthand ? 'data:' : 'expr:') + item.source;
            if (mapHas(compiled, key)) invalid('duplicate compiled WXML expression');
            mapSet(compiled, key, compileExpression(item.source, compiledSource(item.compilation), item.shorthand, document.documentId));
          }
          mapSet(compiledDocuments, document.documentId, compiled);
        }
        mapSet(documents, document.documentId, document);
      }
      for (const document of inputDocuments) validateNodes(document.ast.nodes, 0, document, new NativeMap());
      function collect(document, nodes, output, stack, declarationPass) {
        if (declarationPass) {
          for (const node of nodes) {
            if (node.kind !== 'element' || node.tag === 'wxs') continue;
            if (node.tag === 'template' && own(node.attrs, 'name') && node.attrs.name.trim()) {
              mapSet(output, node.attrs.name, {document, nodes: node.children});
            }
            collect(document, node.children, output, stack, true);
          }
          return;
        }
        // Local declarations are visible even when their call precedes them.
        collect(document, nodes, output, stack, true);
        for (const node of nodes) {
          if (node.kind !== 'element' || node.tag === 'wxs') continue;
          if (node.tag === 'import' || node.tag === 'include') {
            if (!own(node.attrs, 'src')) invalid('WXML ' + node.tag + ' requires src');
            const target = resolveDocument(document, node.attrs.src, documents);
            const edge = node.tag + ':' + target;
            if (stack.includes(edge) || stack.length >= 32) invalid('WXML document dependency cycle or depth exceeded');
            collect(target, mapGet(documents, target).ast.nodes, output, [...stack, edge], false);
          }
          collect(document, node.children, output, stack, false);
        }
      }
      for (const document of inputDocuments) {
        const names = new NativeMap();
        collect(document.documentId, document.ast.nodes, names, [], false);
        mapSet(definitions, document.documentId, names);
      }
    const fingerprints = new NativeMap();
    for (const document of inputDocuments) mapSet(fingerprints, document.documentId,
      stringify(orderedKeys(document.bindings).map(alias => [alias, document.bindings[alias]])));
    return function renderTasks(inputTasks) {
      if (!array(inputTasks)) invalid("registered render requires tasks");
      const ids = new NativeMap(), pendingScopes = new NativeMap(), prepared = [];
      for (const task of inputTasks) {
        if (!record(task) || !nonempty(task.taskId) || !nonempty(task.scopeId) || mapHas(ids, task.taskId)
          || !mapHas(documents, task.documentId) || !record(task.data)) invalid('invalid or duplicate render task');
        mapSet(ids, task.taskId, true);
        let scope = mapGet(scopes, task.scopeId) || mapGet(pendingScopes, task.scopeId);
        if (!scope) { scope = newScope(); mapSet(pendingScopes, task.scopeId, scope); }
        for (const document of inputDocuments) {
          const fingerprint = mapGet(fingerprints, document.documentId);
          if (mapHas(scope.documents, document.documentId)
            && mapGet(scope.documents, document.documentId) !== fingerprint) invalid('document bindings changed without module reload');
        }
        prepared.push({task, scope});
      }
      // No stateful module runs before the entire input and graph are checked.
      for (const item of prepared) {
        mapSet(scopes, item.task.scopeId, item.scope);
        for (const document of inputDocuments) mapSet(item.scope.documents, document.documentId,
          mapGet(fingerprints, document.documentId));
      }
      function jsonValue(scope, value) {
        function decode(tag) {
          switch (tag.type) {
            case 'undefined': case 'null': return null;
            case 'bool': case 'number': case 'string': return tag.value;
            case 'negativeZero': return 0;
            case 'array': return tag.value.map(decode);
            case 'object': {
              const result = create(null);
              for (const key of orderedKeys(tag.value)) {
                if (tag.value[key].type !== 'undefined') result[key] = decode(tag.value[key]);
              }
              return result;
            }
            default: unsupported('non-finite WXML values cannot enter a JSON attribute');
          }
        }
        return decode(scope.encoded(value));
      }
      function textValue(scope, value) {
        if (value === undefined || value === null) return '';
        if (typeof value === 'number' && !finite(value)) unsupported('non-finite WXML expression result cannot enter render text');
        if (typeof value === 'string' || typeof value === 'boolean' || typeof value === 'number') return String(value);
        return jsonText(jsonValue(scope, value));
      }
      const results = [];
      for (const item of prepared) {
        const task = item.task, scope = item.scope;
        const tracer = bindingTracer(task.data), attributeSources = [];
        let lastSource = null;
        function expression(source, data, document, shorthand) {
          const definition = mapGet(documents, document);
          const tracked = tracer.begin(data);
          let value;
          try { value = scope.raw({data: tracked, bindings: definition.bindings, onExternalRead: () => tracer.external()}, compile(source, shorthand, definition)); }
          finally { lastSource = tracer.end(value); }
          return value;
        }
        function attributeSource(site, name, source) {
          attributeSources.push({sourceSite: site, attribute: name, paths: source ? source.paths : [], directPath: source && source.origin && source.origin.path || null, supported: !!source && source.supported});
        }
        function interpolate(source, data, document) {
          let output = '';
          for (const piece of mustaches(source)) output += own(piece, 'literal') ? piece.literal
            : textValue(scope, expression(piece.expression, data, document, false));
          return output;
        }
        function enter(environment, edge, document) {
          if (environment.stack.includes(edge) || environment.stack.length >= 32) invalid('WXML template/include cycle or depth exceeded');
          return {document, definitions: environment.definitions, stack: [...environment.stack, edge]};
        }
        function stripControls(nodes) {
          for (const node of nodes) {
            if (node.kind !== 'element') continue;
            for (const name of ['ifExpr', 'elifExpr', 'elseBranch', 'forExpr', 'forItem', 'forIndex', 'forKey']) delete node.directives[name];
            stripControls(node.children);
          }
          return nodes;
        }
        function nodes(source, data, environment, site, whitespace) {
          const output = [];
          let conditional = false, taken = false;
          for (let index = 0; index < source.length; index++) {
            const node = source[index], nextSite = sourceSite(site, 'node', String(index));
            const separator = node.kind === 'comment' || (node.kind === 'text' && !node.value.trim());
            if (separator || node.kind !== 'element') { output.push(...one(node, data, environment, nextSite, whitespace));
              if (!separator) { conditional = false; taken = false; } continue; }
            const directives = normalizedDirectives(node);
            if (directives.forExpr) { conditional = false; taken = false;
              output.push(...one(node, data, environment, nextSite, whitespace)); continue; }
            if (!directives.ifExpr && !directives.elifExpr && !directives.elseBranch) {
              conditional = false; taken = false; output.push(...one(node, data, environment, nextSite, whitespace)); continue;
            }
            if (directives.ifExpr) { conditional = true; taken = false; }
            else if (!conditional) invalid('wx:elif/wx:else must follow wx:if in the same sibling list');
            if (taken) continue;
            if (directives.ifExpr || directives.elifExpr) {
              if (!expression(directives.ifExpr || directives.elifExpr, data, environment.document, false)) continue;
            }
            taken = true; output.push(...one(node, data, environment, nextSite, whitespace));
          }
          return output;
        }
        function one(node, data, environment, site, whitespace) {
          const document = environment.document;
          // Lexical document provenance is separate from source occurrence,
          // component configuration and the scope which owns a slot listener.
          // It never chooses expression bindings: environment.document does.
          const lexicalOrigin = {documentId: document};
          if (node.kind === 'comment') return [{kind: 'comment', value: node.value, lexicalOrigin}];
          if (node.kind === 'text') {
            if (!whitespace && !node.bindings.length && !node.value.trim() && /[\r\n]/.test(node.value)) return [];
            const bindings = new NativeMap();
            for (const value of node.bindings) mapSet(bindings, value, true);
            for (const piece of mustaches(node.value)) if (piece.expression) mapSet(bindings, piece.expression, true);
            return [{kind: 'text', value: interpolate(node.value, data, document), bindings: [...bindings.keys()].sort(compareKeys), lexicalOrigin}];
          }
          if (node.tag === 'wxs') return [];
          site = node.sourceSite || site;
          const directives = normalizedDirectives(node);
          if (directives.forExpr) {
            const collection = expression(directives.forExpr, data, document, false), entries = [];
            if (array(collection)) { for (let index = 0; index < collection.length; index++) entries.push([index, collection[index]]); }
            else if (record(collection)) for (const key of orderedKeys(collection)) entries.push([key, collection[key]]);
            const output = [];
            for (const entry of entries) {
              const context = copyRecord(data);
              context[directives.forItem || 'item'] = entry[1]; context[directives.forIndex || 'index'] = entry[0];
              tracer.iteration(context, data, directives.forItem || 'item', entry[1], directives.forIndex || 'index', entry[0], collection);
              const clean = copyRecord(directives);
              for (const name of ['forExpr', 'forItem', 'forIndex', 'forKey']) delete clean[name];
              let key = null;
              if (directives.forKey !== undefined) {
                const name = directives.forKey;
                let value;
                if (name === '*this') value = entry[1];
                else if (!name.includes('.')) value = record(entry[1]) && own(entry[1], name) ? entry[1][name] : null;
                else value = expression(name, context, document, false);
                key = textValue(scope, value);
              }
              const iteration = {kind: 'element', tag: node.tag, attrs: node.attrs, bindings: node.bindings,
                boundValues: node.boundValues || create(null), directives: clean, key,
                keyScope: key === null ? null : site, lexicalOrigin, children: node.children};
              // attrs still contain wx:for. Mark normalized control metadata
              // as authoritative so the recursive pass cannot apply it twice.
              const iterationSite = sourceSite(site, key === null ? 'repeat-index' : 'repeat-key', key === null ? textValue(scope, entry[0]) : key);
              output.push(...nodes([iteration], context, environment, iterationSite, whitespace));
            }
            return output;
          }
          let expanded = null;
          if (node.tag === 'import' || node.tag === 'include') {
            const target = resolveDocument(document, node.attrs.src, documents);
            expanded = node.tag === 'import' ? [] : nodes(mapGet(documents, target).ast.nodes, data,
              enter(environment, 'include:' + target, target), sourceSite(site, 'include', target), whitespace);
          } else if (node.tag === 'template') {
            if (own(node.attrs, 'name')) expanded = [];
            else if (own(node.attrs, 'is')) {
              const name = interpolate(node.attrs.is, data, document).trim();
              const definition = mapGet(environment.definitions, name);
              if (!definition) invalid('WXML template target not found: ' + name);
              let context = data;
              if (own(node.attrs, 'data')) {
                const values = expression(dataExpression(node.attrs.data), data, document, true);
                if (!record(values)) invalid('WXML template data must evaluate to an object');
                context = copyRecord(data);
                for (const key of keys(values)) context[key] = values[key];
                tracer.template(context, data, values, dataExpression(node.attrs.data), lastSource);
              }
              const edge = 'template:' + definition.document + ':' + name;
              expanded = stripControls(nodes(definition.nodes, context, enter(environment, edge, definition.document),
                sourceSite(site, 'template', edge), whitespace));
            }
          }
          if (expanded !== null) {
            if (node.key !== undefined && node.key !== null && expanded.length) return [{kind: 'element', tag: 'block',
              attrs: create(null), boundValues: create(null), bindings: [], directives: create(null),
              key: node.key, keyScope: node.keyScope || null, sourceSite: site, lexicalOrigin, children: expanded}];
            return expanded;
          }
          const attrs = create(null), boundValues = create(null), bindings = new NativeMap();
          for (const binding of node.bindings) mapSet(bindings, binding, true);
          for (const name of orderedKeys(node.attrs)) {
            const source = node.attrs[name];
            if (name.startsWith('wx:')) attrs[name] = source;
            else if (node.boundValues && own(node.boundValues, name)) {
              attrs[name] = source; boundValues[name] = node.boundValues[name];
              attributeSource(site, name, null);
            } else {
              const pieces = mustaches(source);
              if (pieces.length === 1 && own(pieces[0], 'expression')) {
                const value = expression(pieces[0].expression, data, document, false);
                const sourceProvenance = lastSource;
                const normalized = jsonValue(scope, value);
                attributeSource(site, name, sourceProvenance);
                attrs[name] = value === undefined || value === null ? ''
                  : typeof value === 'object' ? jsonText(normalized) : textValue(scope, value);
                boundValues[name] = normalized;
              } else attrs[name] = interpolate(source, data, document);
            }
            for (const piece of mustaches(attrs[name], true)) if (piece.expression) mapSet(bindings, piece.expression, true);
          }
          return [{kind: 'element', tag: node.tag, attrs, boundValues, bindings: [...bindings.keys()].sort(compareKeys), directives,
            key: node.key === undefined ? null : node.key, keyScope: node.keyScope || null, sourceSite: site, lexicalOrigin,
            children: nodes(node.children, data, environment, site, whitespace || node.tag === 'text')}];
        }
        const environment = {document: task.documentId, definitions: mapGet(definitions, task.documentId), stack: []};
        const ast = {version: 1, nodes: nodes(mapGet(documents, task.documentId).ast.nodes, task.data, environment,
          sourceSite('', 'document', task.documentId), false)};
        results.push({taskId: task.taskId, ast, attributeSources});
      }
      return {ok: true, results};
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
      registeredDocuments = {programId: input.programId, render: candidate};
      return {ok: true, programId: input.programId};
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
    try {
      if (!array(input)) invalid('scope release batch must be an array');
      const ids = new NativeMap();
      for (const id of input) {
        if (!nonempty(id) || mapHas(ids, id)) invalid('invalid or duplicate scope release');
        mapSet(ids, id, true);
      }
      for (const id of input) mapDelete(scopes, id);
      return {ok: true};
    } catch (error) { return replyError(error); }
  }

  define(root, '__weappContainer_view_load', {value: input => guarded(load, input), writable: false, configurable: false});
  define(root, '__weappContainer_view_evaluate', {value: input => guarded(evaluate, input), writable: false, configurable: false});
  define(root, "__weappContainer_view_register_documents", {
    value: input => staticErrorIsolation(() => guarded(registerDocuments, input, true)), writable: false, configurable: false,
  });
  define(root, "__weappContainer_view_render_registered", {
    value: input => guarded(renderRegistered, input), writable: false, configurable: false,
  });
  define(root, '__weappContainer_view_render', {value: input => guarded(render, input), writable: false, configurable: false});
  define(root, '__weappContainer_view_release_scopes', {value: input => guarded(releaseScopes, input), writable: false, configurable: false});
})();
