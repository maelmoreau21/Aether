package app.aether

import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Outline
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.unit.Density
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.LayoutDirection

/**
 * Continuous (squircle) corners, the Android counterpart of CSS `corner-shape: squircle`
 * used by the web UI and of SwiftUI's `.continuous` style.
 * Each corner is a quarter superellipse |x|^4 + |y|^4 = 1 drawn as one cubic curve.
 * [radius] is the circular radius it stands for: at equal radius a squircle looks almost
 * half as round, so the curve is drawn on [SCALE] times that length, as `--sq` does on the web.
 */
data class SquircleShape(val radius: Dp) : Shape {
    override fun createOutline(size: Size, layoutDirection: LayoutDirection, density: Density): Outline {
        val r = minOf(with(density) { radius.toPx() } * SCALE, size.minDimension / 2)
        // Control points sit 9.1 % of the radius from the corner (12.5 % of the curve
        // midway reaches 2^-1/4, the superellipse point), against 44.8 % for a circle.
        val c = r * 0.091f
        val w = size.width
        val h = size.height
        val path = Path().apply {
            moveTo(0f, r)
            cubicTo(0f, c, c, 0f, r, 0f)
            lineTo(w - r, 0f)
            cubicTo(w - c, 0f, w, c, w, r)
            lineTo(w, h - r)
            cubicTo(w, h - c, w - c, h, w - r, h)
            lineTo(r, h)
            cubicTo(c, h, 0f, h - c, 0f, h - r)
            close()
        }
        return Outline.Generic(path)
    }

    private companion object {
        const val SCALE = 1.75f
    }
}
