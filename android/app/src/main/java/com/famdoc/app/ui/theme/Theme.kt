package com.famdoc.app.ui.theme

import android.app.Activity
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.SideEffect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.platform.LocalView
import androidx.core.view.WindowCompat
import com.famdoc.app.core.config.AppThemeMode

private val LightColorScheme = lightColorScheme(
    primary = RoyalBluePrimary,
    onPrimary = Color.White,
    primaryContainer = RoyalBlueContainer,
    onPrimaryContainer = OnRoyalBlueContainer,
    secondary = TextInkMuted,
    onSecondary = Color.White,
    secondaryContainer = SurfacePaperTintLight,
    onSecondaryContainer = TextInk,
    tertiary = BrandAccent,
    background = CanvasLinen,
    onBackground = TextInk,
    surface = CardSurfaceLight,
    onSurface = TextInk,
    surfaceVariant = SurfacePaperTintLight,
    onSurfaceVariant = TextInkMuted,
    outline = BorderPaperLight,
    error = BrandError,
    errorContainer = BrandErrorContainer,
    onError = Color.White,
    onErrorContainer = BrandError
)

private val DarkColorScheme = darkColorScheme(
    primary = DarkRoyalBluePrimary,
    onPrimary = Color.White,
    primaryContainer = DarkRoyalBlueContainer,
    onPrimaryContainer = OnDarkRoyalBlueContainer,
    secondary = DarkTextInkMuted,
    onSecondary = Color.White,
    secondaryContainer = DarkPaperTint,
    onSecondaryContainer = DarkTextInk,
    tertiary = BrandAccent,
    background = DarkCharcoalCanvas,
    onBackground = DarkTextInk,
    surface = DarkCardSurface,
    onSurface = DarkTextInk,
    surfaceVariant = DarkPaperTint,
    onSurfaceVariant = DarkTextInkMuted,
    outline = DarkBorderPaper,
    error = BrandError,
    errorContainer = Color(0xFF450A0A),
    onError = Color.White,
    onErrorContainer = Color(0xFFFCA5A5)
)

@Composable
fun FamDocTheme(
    themeMode: AppThemeMode = AppThemeMode.SYSTEM,
    darkTheme: Boolean = when (themeMode) {
        AppThemeMode.LIGHT -> false
        AppThemeMode.DARK -> true
        AppThemeMode.SYSTEM -> isSystemInDarkTheme()
    },
    content: @Composable () -> Unit
) {
    val colorScheme = if (darkTheme) DarkColorScheme else LightColorScheme

    val view = LocalView.current
    if (!view.isInEditMode) {
        SideEffect {
            val window = (view.context as Activity).window
            window.statusBarColor = if (darkTheme) DarkCharcoalCanvas.toArgb() else CardSurfaceLight.toArgb()
            window.navigationBarColor = if (darkTheme) DarkCharcoalCanvas.toArgb() else CanvasLinen.toArgb()
            WindowCompat.getInsetsController(window, view).isAppearanceLightStatusBars = !darkTheme
            WindowCompat.getInsetsController(window, view).isAppearanceLightNavigationBars = !darkTheme
        }
    }

    MaterialTheme(
        colorScheme = colorScheme,
        typography = Typography,
        shapes = Shapes,
        content = content
    )
}
