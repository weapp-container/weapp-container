
	(function() {
		"use strict";
		const apply = Reflect.apply;
		const stringify = JSON.stringify;
		const reportError = globalThis.__container_report_error;
		const root = globalThis;
		const invokePageInstance = root.__container_invoke_page_instance;
		const invokeApp = __container_performance.invokeApp;
		const moduleExports = __container_module_owner.exports;
		return function(moduleId, name, args) {
			try {
				const receiver = moduleId == null ? root : moduleExports(moduleId);
				const target = moduleId == null && name === "__container_invoke_page_instance" ? invokePageInstance : moduleId == null && name === "__container_invoke_app" ? invokeApp : receiver[name];
				if (typeof target !== "function") throw new TypeError("target is not callable");
				return stringify(apply(target, root, args)) ?? "null";
			} catch (error) {
				reportError(error);
				throw error;
			}
		};
	})();
