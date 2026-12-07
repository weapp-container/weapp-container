package dev.weapp.vendor

import android.app.Activity
import android.os.Bundle
import android.widget.Button
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.TextView
import com.sonofmagic.weapp.container.sdk.HostErrorCode
import com.sonofmagic.weapp.container.sdk.HostMethod
import com.sonofmagic.weapp.container.sdk.PackSource
import com.sonofmagic.weapp.container.sdk.WeappContainerSession
import com.sonofmagic.weapp.container.sdk.WeappContainerView
import org.json.JSONObject

class MainActivity : Activity() {
    private enum class Pack(val directory: String, val storageKey: String) {
        PRIMARY("primary", "vendor-demo"),
        SECONDARY("secondary", "vendor-demo-secondary"),
    }

    private lateinit var content: FrameLayout
    private lateinit var status: TextView
    private lateinit var restart: Button
    private lateinit var exit: Button
    private var switchPack: Button? = null
    private var pack = Pack.PRIMARY
    private var session: WeappContainerSession? = null
    private var surface: WeappContainerView? = null
    @Volatile private var rejectProfile = false

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        status = TextView(this)
        content = FrameLayout(this)
        restart = Button(this).apply {
            text = "Reopen"
            setOnClickListener { transition(pack) }
        }
        exit = Button(this).apply {
            text = "Return to host"
            setOnClickListener { transition(null) }
        }
        if (assets.list("portable-pack/secondary")?.contains("manifest.json") == true) {
            switchPack = Button(this).apply {
                text = "Switch pack"
                setOnClickListener {
                    transition(if (pack == Pack.PRIMARY) Pack.SECONDARY else Pack.PRIMARY)
                }
            }
        }
        val rejection = Button(this).apply {
            text = "Reject profile"
            setOnClickListener {
                rejectProfile = !rejectProfile
                text = if (rejectProfile) "Allow profile" else "Reject profile"
            }
        }
        setContentView(LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            addView(LinearLayout(this@MainActivity).apply {
                addView(restart)
                addView(rejection)
                addView(exit)
            })
            switchPack?.let { addView(it) }
            addView(status)
            addView(content, LinearLayout.LayoutParams(-1, 0, 1f))
        })
        open()
    }

    private fun open() {
        val next = WeappContainerSession(this, pack.storageKey)
        val view = WeappContainerView(this)
        session = next
        surface = view
        next.registerHostMethod("company.getProfile", HostMethod { _, reply ->
            if (rejectProfile) {
                reply.reject(HostErrorCode.PERMISSION_DENIED, "Profile access denied")
            } else {
                reply.resolve(JSONObject().put("displayName", "Android host"))
            }
        })
        content.addView(view, FrameLayout.LayoutParams(-1, -1))
        view.bind(next)
        status.text = "Loading"
        val asset = if (switchPack == null) "portable-pack" else "portable-pack/${pack.directory}"
        next.load(PackSource.Asset(asset)).whenComplete { _, error ->
            runOnUiThread {
                if (session === next) status.text = error?.message ?: "Ready"
            }
        }
    }

    private fun transition(target: Pack?) {
        restart.isEnabled = false
        exit.isEnabled = false
        switchPack?.isEnabled = false
        close().whenComplete { _, error ->
            runOnUiThread {
                if (isDestroyed) return@runOnUiThread
                restart.isEnabled = true
                exit.isEnabled = target != null && error == null
                switchPack?.isEnabled = true
                when {
                    error != null -> status.text = error.message
                    target == null -> status.text = "Native host"
                    else -> {
                        pack = target
                        open()
                    }
                }
            }
        }
    }

    private fun close(): java.util.concurrent.CompletableFuture<Unit> {
        val closing = session ?: return java.util.concurrent.CompletableFuture.completedFuture(Unit)
        val retiring = checkNotNull(surface)
        session = null
        surface = null
        val detached = retiring.unbindAsync()
        content.removeView(retiring)
        return detached.handle { _, detachError -> detachError }.thenCompose { detachError ->
            closing.closeAsync().thenApply {
                if (detachError != null) throw detachError
            }
        }
    }

    override fun onResume() {
        super.onResume()
        session?.setForeground(true)
    }

    override fun onPause() {
        session?.setForeground(false)
        super.onPause()
    }

    override fun onDestroy() {
        close()
        super.onDestroy()
    }
}
