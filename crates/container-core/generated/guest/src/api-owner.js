
	(function() {
		const isArray = Array.isArray;
		const getOwnPropertyDescriptor = Object.getOwnPropertyDescriptor;
		const ownKeys = Reflect.ownKeys;
		let currentOwner = null;
		let domQueryEnabled = false;
		let domQueryRevision = 0;
		globalThis.__container_set_dom_query_contract = function(contract) {
			const object = contract && typeof contract === "object" && !isArray(contract);
			const version = object && getOwnPropertyDescriptor(contract, "version");
			const enabled = object && getOwnPropertyDescriptor(contract, "enabled");
			if (!object || ownKeys(contract).length !== 2 || !version || version.value !== "1.0" || !enabled || typeof enabled.value !== "boolean") {
				throw {
					code: "ERR_PROTOCOL_VERSION",
					message: "DOM query requires the explicit version 1.0 contract"
				};
			}
			if (domQueryEnabled !== enabled.value) domQueryRevision += 1;
			domQueryEnabled = enabled.value;
		};
		globalThis.__container_dom_query_enabled = function() {
			return domQueryEnabled;
		};
		globalThis.__container_dom_query_revision = function() {
			return domQueryRevision;
		};
		globalThis.__container_run_with_api_owner = function(owner, thunk) {
			const previous = currentOwner;
			currentOwner = owner;
			try {
				return thunk();
			} finally {
				currentOwner = previous;
			}
		};
		globalThis.__container_capture_api_owner = function() {
			const owner = currentOwner;
			return owner && typeof owner === "object" && !owner.__container_disposed && !owner.__container_detached_lifecycle && typeof __container_component_selection_context === "function" && __container_component_selection_context(owner) ? owner : null;
		};
		globalThis.__container_api_owner_for_observer = function() {
			return currentOwner;
		};
		globalThis.__container_with_observer_owner = function(owner, callback, args) {
			return __container_run_with_api_owner(owner, function() {
				return callback.apply(owner, args || []);
			});
		};
	})();
