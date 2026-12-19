package com.jarvis.screencontrol

import android.graphics.Rect
import android.os.SystemClock
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo

/** An exact selector tied to one app. The recording never stores coordinates or editable text. */
data class DemonstratedTap(
    val packageName: String,
    val viewId: String,
    val label: String,
    val checked: Boolean?,
    val position: String = "",
) {
    companion object {
        @Suppress("DEPRECATION")
        internal fun from(event: AccessibilityEvent): DemonstratedTap? {
            val pkg = event.packageName?.toString()?.takeIf(String::isNotBlank) ?: return null
            val node = event.source ?: return null
            try {
                return fromNode(pkg, node)
            } finally {
                @Suppress("DEPRECATION")
                node.recycle()
            }
        }

        internal fun fromNode(pkg: String, node: AccessibilityNodeInfo, selecting: Boolean = false): DemonstratedTap? {
            if (node.isEditable || node.isPassword || !node.isEnabled) return null
            val id = node.viewIdResourceName.orEmpty().takeIf { it.toByteArray().size <= 250 }.orEmpty()
            val label = label(node).takeIf { it.toByteArray().size <= 240 }.orEmpty()
            val position = if (id.isEmpty() && label.isEmpty()) positionOf(node) ?: return null else ""
            val checked = node.isChecked.takeIf { node.isCheckable }?.let { if (selecting) !it else it }
            return DemonstratedTap(pkg, id, label, checked, position)
        }

        /**
         * Some Compose buttons expose ACTION_CLICK without a description or resource ID.
         * Use the ancestry and rounded placement in the window to recognize that node again.
         */
        @Suppress("DEPRECATION")
        private fun positionOf(node: AccessibilityNodeInfo): String? {
            if (!node.isClickable || !node.isVisibleToUser) return null
            val path = mutableListOf<Int>()
            var child = node
            try {
                while (path.size < 24) {
                    val parent = child.parent
                    if (parent == null) {
                        val target = Rect().also(node::getBoundsInScreen)
                        val window = Rect().also(child::getBoundsInScreen)
                        if (path.isEmpty() || target.isEmpty || window.isEmpty || !window.contains(target)) return null
                        return signature(node, path.asReversed(), window)
                    }
                    val index = try {
                        (0 until parent.childCount.coerceAtMost(600)).firstOrNull { index ->
                            parent.getChild(index)?.let { candidate ->
                                try { candidate == child } finally { candidate.recycle() }
                            } == true
                        }
                    } catch (e: Exception) {
                        parent.recycle()
                        throw e
                    }
                    if (child !== node) child.recycle()
                    child = parent
                    path.add(index ?: return null)
                }
                return null
            } finally {
                if (child !== node) child.recycle()
            }
        }

        private fun signature(node: AccessibilityNodeInfo, path: List<Int>, window: Rect): String {
            val rect = Rect().also(node::getBoundsInScreen)
            val bounds = listOf(
                (rect.left - window.left) * 50 / window.width(),
                (rect.top - window.top) * 50 / window.height(),
                (rect.right - window.left) * 50 / window.width(),
                (rect.bottom - window.top) * 50 / window.height(),
            )
            return "${path.joinToString(".")}:${node.className}:${bounds.joinToString(".")}"
        }

        @Suppress("DEPRECATION")
        private fun replayPosition(
            root: AccessibilityNodeInfo,
            tap: DemonstratedTap,
            cancelled: () -> Boolean,
            clicked: Boolean,
        ): Boolean? {
            val path = tap.position.substringBefore(':').split('.').map { it.toIntOrNull() ?: return null }
            val window = Rect().also(root::getBoundsInScreen)
            if (path.isEmpty() || path.size > 24 || window.isEmpty) return null
            var node = root
            try {
                for (index in path) {
                    if (node.packageName?.toString() != tap.packageName || index !in 0 until node.childCount) return null
                    val child = node.getChild(index) ?: return null
                    if (node !== root) node.recycle()
                    node = child
                }
                if (!node.isClickable || !node.isEnabled || !node.isVisibleToUser || node.isEditable || node.isPassword ||
                    node.packageName?.toString() != tap.packageName || signature(node, path, window) != tap.position || cancelled()) return null
                if (tap.checked != null && !node.isCheckable) return null
                return if (tap.checked != null && tap.checked == node.isChecked) true
                else if (!clicked && node.performAction(AccessibilityNodeInfo.ACTION_CLICK)) tap.checked == null
                else null
            } finally {
                if (node !== root) node.recycle()
            }
        }

        private fun label(node: AccessibilityNodeInfo): String =
            (node.contentDescription?.toString()?.takeIf(String::isNotBlank) ?: node.text?.toString()).orEmpty().trim()

        @Suppress("DEPRECATION")
        internal fun replay(
            tap: DemonstratedTap,
            readRoot: () -> AccessibilityNodeInfo?,
            cancelled: () -> Boolean,
        ): Boolean {
            val deadline = SystemClock.elapsedRealtime() + 3_000
            var clicked = false
            while (!cancelled() && SystemClock.elapsedRealtime() < deadline) {
                val root = readRoot()
                if (root != null) {
                    val nodes = mutableListOf(root)
                    try {
                        if (root.packageName?.toString() == tap.packageName && tap.position.isNotEmpty()) {
                            when (replayPosition(root, tap, cancelled, clicked)) {
                                true -> return true
                                false -> clicked = true
                                null -> Unit
                            }
                        } else if (root.packageName?.toString() == tap.packageName) {
                            var index = 0
                            var match: AccessibilityNodeInfo? = null
                            var ambiguous = false
                            while (index < nodes.size && nodes.size <= 600) {
                                val node = nodes[index++]
                                if (node.isVisibleToUser && node.isEnabled && node.isClickable &&
                                    !node.isEditable && !node.isPassword &&
                                    node.packageName?.toString() == tap.packageName &&
                                    (tap.viewId.isEmpty() || node.viewIdResourceName == tap.viewId) &&
                                    (tap.label.isEmpty() || (tap.checked != null && tap.viewId.isNotEmpty()) || label(node) == tap.label)) {
                                    if (match != null) { ambiguous = true; break }
                                    match = node
                                }
                                for (i in 0 until node.childCount.coerceAtMost(601 - nodes.size)) {
                                    node.getChild(i)?.let(nodes::add)
                                }
                            }
                            if (!ambiguous && index == nodes.size && match != null && !cancelled()) {
                                if (tap.checked != null && !match.isCheckable) return false
                                if (tap.checked != null && tap.checked == match.isChecked) return true
                                if (!clicked) {
                                    clicked = match.performAction(AccessibilityNodeInfo.ACTION_CLICK)
                                    if (clicked && tap.checked == null) return true
                                }
                            }
                        }
                    } finally {
                        nodes.forEach { it.recycle() }
                    }
                }
                SystemClock.sleep(120)
            }
            return false
        }
    }
}
