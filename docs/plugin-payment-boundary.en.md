# Plugins and payment

[简体中文](plugin-payment-boundary.md)

The host completes plugin sales and mini-program collection itself. Weapp Container does not create orders, verify payment, store merchant keys, or ship a WeChat or Alipay SDK. This page records the current registration boundary. It is not legal advice; whether an author or host may collect money depends on their own license and contract. The core repository stays Apache-2.0.

<a id="paid-plugins"></a>
## Selling plugins

The author collects through their own company, for example by contract, invoice, or their own merchant account. The buyer receives a plugin package the host links into its application. DevTools has no purchase flow.

The host calls `register_plugin` before it configures host services and before `app.init`. Registration after that point is rejected with `plugins must be registered before host services and app.init`. The host compiles the plugin into the embedding binary; the runtime accepts only trusted plugins that are already registered. The entry points are [`HostSession::register_plugin`](../crates/container-host-common/src/lib_modules/host_session_implementation_from_manifest_json.rs) and [`Session::register_plugin`](../crates/container-runtime/src/session_dispatch.rs).

Plugin APIs use `weappContainer.plugin.<id>.*`, and component namespaces use `plugin://<id>/`. Manifests are checked by [`@weapp-container/plugin-contract`](../packages/plugin-contract/src/index.ts). Any entitlement check lives in the host or in the plugin, and it runs before `register_plugin`. The runtime only observes whether that plugin is registered. An unregistered API stays out of the plugin capability map and is not recorded as an unpaid order.

Ownership of `plugin://` page routes is not implemented. Rewriting a route to a target that contains `://` returns `UnsupportedCapability` with `plugin route ownership is not implemented`. Buying a plugin does not enable that route.

Paid artifacts use their own license. The core runtime continues to ship under Apache-2.0.

<a id="host-payment"></a>
## Mini-program payment

`wx.requestPayment` and `weappContainer.payment.request` forward only to a channel the host has already configured. With no channel, neither API is registered.

The Harmony reference host registers no payment API when its channel array is empty. Each `HarmonyNativePaymentChannel` names the channel, product, and launch kind, and calls the corresponding official SDK. `pay` settles on that SDK operation's real terminal callback, including cancellation and error; opening an external page is not payment success. The caller passes a trusted `orderId` and may also pass `timeout`. Guest signatures and any other fields are rejected. The adapter reads an order bound to the current application, user, and epoch from the host backend, then keeps querying that same order after the wallet callback until the backend reports `paid`. Cancelling the wait does not reverse a transaction that was already submitted. After a timeout, query the original order before opening another one. See the [Harmony reference host](../examples/hosts/harmony/REFERENCE_HOST.md#explicit-payment-channels).

The Web host passes callbacks on `BrowserHostServices`' `payment` object: `requestLegacy` is `wx.requestPayment`, and `request` is `weappContainer.payment.request`. When a callback is not a function, that API is not registered. The default construction omits `wx.requestPayment`; [`browser-host-services.test.mjs`](../examples/hosts/web-wasm/browser-host-services.test.mjs) asserts this. Registration is in [`browser-host-services.mjs`](../examples/hosts/web-wasm/browser-host-services.mjs).

A payment plugin is a library linked by the host application, not a module built into the runtime. It can do two independent things: call `register_plugin` before startup, and supply a channel to the host payment entry. The mini-program still calls `wx.requestPayment`. It does not switch to `weappContainer.plugin.<id>.*`.

A host without a payment license or merchant account brings its own qualified channel, or leaves the payment APIs unregistered. The container does not collect on that host's behalf.

<a id="out-of-scope"></a>
## What the container does not take on

These stay in the author's or the host's own systems. This repository does not implement them:

- an in-container checkout, or charges taken by a plugin marketplace
- custody of merchant keys, payment SDK credentials, or wallet callbacks
- marking an order paid from a guest signature, a client result, or wallet success
- a license server, a payment callback, or a device lock
