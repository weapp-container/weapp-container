  function evaluate(input) {
    if (!array(input)) invalid("expression batch must be an array");
    const ids = new NativeMap(),
      prepared = list(),
      pendingScopes = new NativeMap(),
      pendingDocuments = new NativeMap();
    for (let index = 0; index < input.length; index++) {
      const task = input[index];
      if (
        !task ||
        !nonempty(task.taskId) ||
        !nonempty(task.scopeId) ||
        !documentId(task.documentId) ||
        !nonempty(task.expression) ||
        !record(task.data) ||
        !stringMap(task.bindings) ||
        mapHas(ids, task.taskId)
      )
        invalid("invalid or duplicate expression task");
      mapSet(ids, task.taskId, true);
      validateBindings(task.bindings);
      const run = compileExpression(
        task.expression,
        undefined,
        false,
        task.documentId,
      );
      let scope =
        mapGet(scopes, task.scopeId) || mapGet(pendingScopes, task.scopeId);
      if (!scope) {
        scope = newScope();
        mapSet(pendingScopes, task.scopeId, scope);
      }
      const fingerprint = jsonText(
        map(orderedKeys(task.bindings), (name) =>
          list(name, task.bindings[name]),
        ),
      );
      if (
        mapHas(scope.documents, task.documentId) &&
        mapGet(scope.documents, task.documentId) !== fingerprint
      ) {
        invalid("document bindings changed without module reload");
      }
      const pendingKey = jsonText(list(task.scopeId, task.documentId));
      if (
        mapHas(pendingDocuments, pendingKey) &&
        mapGet(pendingDocuments, pendingKey) !== fingerprint
      ) {
        invalid("document bindings disagree within the batch");
      }
      mapSet(pendingDocuments, pendingKey, fingerprint);
      push(prepared, recordOf({ task, run, scope, fingerprint }));
    }
    const results = list();
    for (let index = 0; index < prepared.length; index++) {
      const item = prepared[index],
        task = item.task;
      mapSet(scopes, task.scopeId, item.scope);
      mapSet(item.scope.documents, task.documentId, item.fingerprint);
    }
    for (let index = 0; index < prepared.length; index++) {
      const item = prepared[index],
        task = item.task,
        scope = item.scope;
      push(
        results,
        recordOf({
          taskId: task.taskId,
          value: scope.encoded(scope.raw(task, item.run)),
        }),
      );
    }
    return recordOf({ ok: true, results });
  }
  function validateBindings(bindings) {
    const names = keys(bindings);
    for (let index = 0; index < names.length; index++) {
      const name = names[index];
      if (!validAlias(name) || !mapHas(modules, bindings[name]))
        invalid("invalid modern lexical binding");
    }
  }

  // The traversal below mirrors the legacy WXML contract. Its control flow,
  // lexical document provenance and typed render sinks stay shared in behavior;
  // all host method calls use captured intrinsics rather than mutable globals.
  function record(value) {
    return value !== null && typeof value === "object" && !array(value);
  }
  function stringMap(value) {
    return (
      record(value) &&
      every(keys(value), (key) => typeof value[key] === "string")
    );
  }
  function copyRecord(value) {
    const result = create(null);
    {
      const __items0 = keys(value);
      for (let __index0 = 0; __index0 < __items0.length; __index0++) {
        const key = __items0[__index0];
        result[key] = value[key];
      }
    }
    return result;
  }
  function documentId(value) {
    return (
      nonempty(value) &&
      stringEndsWith(value, ".wxml") &&
      !test(/[\\#?:\u0000-\u001f\u007f-\u009f]/, value) &&
      !stringStartsWith(value, "/") &&
      every(split(value, "/"), (part) => part && part !== "." && part !== "..")
    );
  }
  function utf8Length(value) {
    let length = 0;
    for (let index = 0; index < value.length; index++) {
      const code = stringCodePointAt(value, index);
      length += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4;
      if (code >= 0x10000) index++;
    }
    return length;
  }
  // Evaluator-owned provenance; captured operations also work in the modern
  // realm where modules may replace native prototypes and serialization hooks.
  const bindingGet = Reflect.get, bindingOwnKeys = Reflect.ownKeys;
  const bindingString = String, bindingNumber = Number;
  const bindingExec = Function.prototype.call.bind(RegExp.prototype.exec);
  const bindingSetPrototype = Object.setPrototypeOf;
  const bindingSort = Function.prototype.call.bind(Array.prototype.sort);
  function bindingRecord(fields) {
    const output = create(null);
    const names = keys(fields);
    for (let index = 0; index < names.length; index++) output[names[index]] = fields[names[index]];
    return output;
  }
  function bindingList() { return bindingSetPrototype([], null); }
  // Encode only evaluator-owned scalar path parts. Native JSON writers may
  // use mutable Array intrinsics internally even for null-prototype inputs.
  function bindingPathKey(path) {
    let result = '[';
    for (let index = 0; index < path.length; index++)
      result += (index ? ',' : '') + stringify(path[index]);
    return result + ']';
  }
  function bindingOriginKey(origin) {
    return (origin.supported ? 'supported:' : 'unknown:') +
      (origin.path ? bindingPathKey(origin.path) : 'literal');
  }
  function bindingPush(target, value) { define(target, bindingString(target.length), {value, writable:true,enumerable:true,configurable:true}); }
  function bindingTracer(initial) {
    const contexts = new NativeWeakMap(), origins = new NativeWeakMap(), cache = new NativeWeakMap();
    let active = null;
    function literal() { return bindingRecord({paths: bindingList(), supported: true}); }
    function unknown() { return bindingRecord({paths: bindingList(), supported: false}); }
    function path(value) { const paths=bindingList(); bindingPush(paths,value); return bindingRecord({path:value,paths,supported:true}); }
    function copyPath(value, part) { const output=bindingList(); for(let index=0;index<value.length;index++) bindingPush(output,value[index]); bindingPush(output,part); return output; }
    function member(origin, key, isArray) {
      if (!origin || !origin.supported || !origin.path) return unknown();
      if (isArray) { const number=bindingNumber(key); if (number<0 || number%1!==0 || bindingString(number)!==bindingString(key)) return unknown(); return path(copyPath(origin.path,number)); }
      return path(copyPath(origin.path,bindingString(key)));
    }
    const initialOrigins=create(null), initialKeys=keys(initial);
    for(let index=0;index<initialKeys.length;index++) {const key=initialKeys[index], value=bindingList(); bindingPush(value,key); initialOrigins[key]=path(value);}
    weakSet(contexts,initial,initialOrigins);
    function observe(origin) {
      if(!active) return;
      if(!origin || !origin.supported) active.supported=false;
      else for(let index=0;index<origin.paths.length;index++) bindingPush(active.paths,origin.paths[index]);
    }
    function wrap(value,origin) {
      if(value===null || typeof value!=='object') return value;
      if(weakHas(origins,value)) return value;
      let entries=weakGet(cache,value);
      if(!entries) {entries=new NativeMap();weakSet(cache,value,entries);}
      // Paths are fresh null-prototype arrays and never contain guest objects.
      const key=bindingOriginKey(origin);
      if(mapHas(entries,key)) return mapGet(entries,key);
      const handler=bindingRecord({get(target,key) {
        if(typeof key==='symbol') return bindingGet(target,key,target);
        const next=member(origin,key,array(target));
        if(!own(target,key)) {if(active) active.supported=false;return bindingGet(target,key,target);}
        observe(next);return wrap(bindingGet(target,key,target),next);
      },ownKeys(target) {observe(origin);return bindingOwnKeys(target);}});
      const proxy=new NativeProxy(value,handler);weakSet(origins,proxy,origin);mapSet(entries,key,proxy);return proxy;
    }
    function contextOrigins(data) {return weakGet(contexts,data)||create(null);}
    return bindingRecord({
      begin(data) {
        active=bindingRecord({paths:bindingList(),supported:true});const roots=contextOrigins(data);
        return new NativeProxy(data,bindingRecord({get(target,key) {const origin=typeof key==='string'&&own(roots,key)?roots[key]:unknown();observe(origin);return wrap(bindingGet(target,key,target),origin);}}));
      },
      external() {if(active) active.supported=false;},
      end(value) {
        const result=active||unknown();active=null;const unique=new NativeMap(), paths=bindingList();
        for(let index=0;index<result.paths.length;index++) {const item=result.paths[index], key=bindingPathKey(item);if(!mapHas(unique,key)){mapSet(unique,key,true);bindingPush(paths,item);}}
        const filtered=bindingList();
        for(let index=0;index<paths.length;index++) {const item=paths[index];let prefix=false;
          for(let other=0;other<paths.length&&!prefix;other++) {const candidate=paths[other];if(candidate.length<=item.length) continue;let equal=true;for(let part=0;part<item.length;part++) if(item[part]!==candidate[part]){equal=false;break;}if(equal) prefix=true;}
          if(!prefix) bindingPush(filtered,item);
        }
        bindingSort(filtered,(a,b)=>compareKeys(bindingPathKey(a),bindingPathKey(b)));result.paths=filtered;result.origin=value&&typeof value==='object'?weakGet(origins,value):null;return result;
      },
      iteration(context,previous,itemName,item,indexName,index,collection) {
        const roots=copyRecord(contextOrigins(previous));const collectionOrigin=collection&&typeof collection==='object'?weakGet(origins,collection):null;
        roots[itemName]=item&&typeof item==='object'&&weakHas(origins,item)?weakGet(origins,item):member(collectionOrigin,index,array(collection));
        roots[indexName]=literal();weakSet(contexts,context,roots);
      },
      template(context,previous,values,source,trace) {
        const roots=copyRecord(contextOrigins(previous)), valueOrigin=weakGet(origins,values), names=keys(values);
        const safe=trace && trace.supported && !bindingExec(/[?&|+*\/=();]/,source) && !bindingExec(/\[\s*[A-Za-z_$]/,source);
        for(let index=0;index<names.length;index++){const key=names[index],value=values[key];roots[key]=!safe?unknown():value&&typeof value==='object'&&weakHas(origins,value)?weakGet(origins,value):member(valueOrigin,key,false);}
        weakSet(contexts,context,roots);
      },
    });
  }

  function sourceSite(parent, kind, value) {
    return parent + "/" + kind + utf8Length(value) + ":" + value;
  }
  function compareKeys(left, right) {
    // Rust's BTreeMap follows UTF-8 scalar ordering, including astral keys.
    let a = 0,
      b = 0;
    while (a < left.length && b < right.length) {
      const x = stringCodePointAt(left, a),
        y = stringCodePointAt(right, b);
      if (x !== y) return x < y ? -1 : 1;
      a += x >= 0x10000 ? 2 : 1;
      b += y >= 0x10000 ? 2 : 1;
    }
    return a < left.length ? 1 : b < right.length ? -1 : 0;
  }
  function orderedKeys(value) {
    return sort(keys(value), compareKeys);
  }
  // Serialize trusted normalized output without invoking toJSON, inherited
  // array setters, user iterators or mutable JSON globals. Primitive quoting
  // uses the captured native writer; it never pushes an object on its stack.
  function jsonText(value) {
    if (array(value)) {
      let result = "[";
      for (let index = 0; index < value.length; index++) {
        const encoded = jsonText(value[index]);
        result +=
          (index ? "," : "") + (encoded === undefined ? "null" : encoded);
      }
      return result + "]";
    }
    if (record(value)) {
      let result = "{",
        count = 0;
      const names = orderedKeys(value);
      for (let index = 0; index < names.length; index++) {
        const name = names[index],
          encoded = jsonText(value[name]);
        if (encoded === undefined) continue;
        result += (count++ ? "," : "") + stringify(sinkString(name)) + ":" + encoded;
      }
      return result + "}";
    }
    return stringify(typeof value === "string" ? sinkString(value) : value);
  }
  function validBindings(value) {
    if (!array(value)) return false;
    const found = new NativeMap();
    {
      const __items1 = value;
      for (let __index1 = 0; __index1 < __items1.length; __index1++) {
        const binding = __items1[__index1];
        if (!nonempty(binding) || mapHas(found, binding)) return false;
        mapSet(found, binding, true);
      }
    }
    return true;
  }
  function validAlias(value) {
    return (
      typeof value === "string" &&
      test(identifier, value) &&
      !includes(
        " break case catch class const continue debugger default delete do else enum export extends false finally for function if implements import in instanceof interface let new null package private protected public return static super switch this throw true try typeof var void while with yield await ",
        " " + value + " ",
      )
    );
  }
  function resolveDocument(from, request, documents) {
    if (!nonempty(request) || test(/[\\#?\u0000-\u001f]/, request))
      invalid("invalid WXML document reference");
    const source = stringTrim(request);
    const relative = stringStartsWith(source, "template:")
      ? slice(source, 9)
      : source;
    const parts = stringStartsWith(relative, "/")
      ? list()
      : slice(split(from, "/"), 0, -1);
    {
      const __items2 = split(relative, "/");
      for (let __index2 = 0; __index2 < __items2.length; __index2++) {
        const part = __items2[__index2];
        if (!part || part === ".") continue;
        if (part === "..") {
          if (!parts.length)
            invalid("WXML document reference escapes the package root");
          pop(parts);
        } else push(parts, part);
      }
    }
    const resolved = join(parts, "/");
    if (mapHas(documents, resolved)) return resolved;
    // Preserve the existing IR evaluator's package-relative map alias.
    const direct = replacePrefix(relative);
    if (documentId(direct) && mapHas(documents, direct)) return direct;
    invalid("WXML document target not found: " + source);
  }
  function mustaches(source, metadataOnly) {
    const pieces = list();
    let cursor = 0;
    while (cursor < source.length) {
      const start = stringIndexOf(source, "{{", cursor);
      if (start < 0) {
        push(pieces, recordOf({ literal: slice(source, cursor) }));
        break;
      }
      if (start > cursor)
        push(pieces, recordOf({ literal: slice(source, cursor, start) }));
      let quote = "",
        escaped = false,
        braces = 0,
        end = -1;
      for (let index = start + 2; index < source.length; index++) {
        const character = source[index];
        if (quote) {
          if (escaped) escaped = false;
          else if (character === "\\") escaped = true;
          else if (character === quote) quote = "";
        } else if (character === "'" || character === '"' || character === "`")
          quote = character;
        else if (character === "{") braces++;
        else if (character === "}" && braces) braces--;
        else if (character === "}" && source[index + 1] === "}") {
          end = index;
          break;
        }
      }
      if (end < 0) {
        if (metadataOnly) break;
        invalid("unterminated WXML mustache expression");
      }
      const expression = stringTrim(slice(source, start + 2, end));
      if (!expression && !metadataOnly)
        invalid("empty WXML mustache expression");
      push(pieces, recordOf({ expression }));
      cursor = end + 2;
    }
    return pieces;
  }
  function directiveExpression(value) {
    if (typeof value !== "string") return undefined;
    let source = stringTrim(value);
    if (stringStartsWith(source, "{{") && stringEndsWith(source, "}}"))
      source = stringTrim(slice(source, 2, -2));
    return source || undefined;
  }
  function normalizedDirectives(node) {
    const result = copyRecord(node.directives || create(null));
    // Normalized directives are authoritative. A loop's recursive clean node
    // deliberately retains its source attrs while removing forExpr here.
    if (node.directives !== undefined) return result;
    {
      const __items3 = list(
        list("ifExpr", "wx:if"),
        list("elifExpr", "wx:elif"),
        list("forExpr", "wx:for"),
        list("forItem", "wx:for-item"),
        list("forIndex", "wx:for-index"),
        list("forKey", "wx:key"),
      );
      for (let __index3 = 0; __index3 < __items3.length; __index3++) {
        const pair = __items3[__index3];
        if (!own(result, pair[0]) && own(node.attrs, pair[1])) {
          const value = directiveExpression(node.attrs[pair[1]]);
          if (value !== undefined) result[pair[0]] = value;
        }
      }
    }
    if (!own(result, "elseBranch") && own(node.attrs, "wx:else"))
      result.elseBranch = true;
    return result;
  }
  // One bounded, realm-local document program. A failed ordinary candidate
  // never replaces this accepted registry; module reload clears it.
  let registeredDocuments = null;
  // QuickJS stores these hooks in context state and invokes prepareStackTrace
  // eagerly while creating even a native SyntaxError. Capture native accessors
  // before app code; an app may later shadow/nonconfigure the public properties.
  // V8's absent/data descriptors do not use this context-accessor branch.
  const prepareHook = descriptor(NativeError, "prepareStackTrace");
  const limitHook = descriptor(NativeError, "stackTraceLimit");
  const nativePrepareGet = prepareHook && typeof prepareHook.get === "function" && typeof prepareHook.set === "function" ? prepareHook.get : null;
  const nativePrepareSet = nativePrepareGet ? prepareHook.set : null;
  const nativeLimitGet = limitHook && typeof limitHook.get === "function" && typeof limitHook.set === "function" ? limitHook.get : null;
  const nativeLimitSet = nativeLimitGet ? limitHook.set : null;
  function staticErrorIsolation(run) {
    let prepare, limit;
    if (nativePrepareGet) {
      prepare = apply(nativePrepareGet, NativeError, list());
      apply(nativePrepareSet, NativeError, list(undefined));
    }
    if (nativeLimitGet) {
      limit = apply(nativeLimitGet, NativeError, list());
      apply(nativeLimitSet, NativeError, list(0));
    }
    try { return run(); }
    finally {
      if (nativeLimitSet) apply(nativeLimitSet, NativeError, list(limit));
      if (nativePrepareSet) apply(nativePrepareSet, NativeError, list(prepare));
    }
  }
  const nativeSyntaxErrorPrototype = root.SyntaxError.prototype;
  function staticErrorMessage(error) {
    if (error !== null && (typeof error === "object" || typeof error === "function")) {
      const property = descriptor(error, "message");
      if (property && own(property, "value") && typeof property.value === "string")
        return property.value;
    }
    return "View document program rejected";
  }
  function registrationError(error) {
    return recordOf({ok: false, documentProgramRejected: weakHas(internalErrors, error),
      error: recordOf({code: weakHas(internalErrors, error) ? weakGet(internalErrors, error) : "ERR_VIEW_EXECUTION",
        message: diagnosticString(staticErrorMessage(error))})});
  }
