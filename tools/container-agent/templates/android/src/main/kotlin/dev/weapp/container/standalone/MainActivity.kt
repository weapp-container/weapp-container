package dev.weapp.container.standalone

import android.app.Activity
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.widget.FrameLayout
import android.widget.TextView
import com.sonofmagic.weapp.container.sdk.PackSource
import com.sonofmagic.weapp.container.sdk.WeappContainerSession
import com.sonofmagic.weapp.container.sdk.WeappContainerView

class MainActivity : Activity() {
    private lateinit var surface: WeappContainerView
    private var session: WeappContainerSession? = null

    override fun onCreate(state: Bundle?) {
        super.onCreate(state)
        val content = FrameLayout(this)
        surface = WeappContainerView(this)
        val status = TextView(this).apply { text = "Loading…" }
        content.addView(surface, FrameLayout.LayoutParams(-1, -1))
        content.addView(status, FrameLayout.LayoutParams(-2, -2, Gravity.CENTER))
        setContentView(content)

        val current = WeappContainerSession(this, "standalone")
        session = current
        surface.bind(current)
        current.load(PackSource.Asset("portable-pack")).whenComplete { _, error ->
            runOnUiThread {
                if (session !== current) return@runOnUiThread
                if (error == null) status.visibility = View.GONE
                else status.text = error.cause?.message ?: error.message ?: "Unable to open project"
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
        val retiring = session
        session = null
        if (retiring != null) {
            surface.unbindAsync().whenComplete { _, _ -> retiring.closeAsync() }
        }
        super.onDestroy()
    }
}
