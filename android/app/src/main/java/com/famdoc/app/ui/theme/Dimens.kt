package com.famdoc.app.ui.theme

import androidx.compose.ui.unit.dp

/**
 * Centralized Mobile Design System Dimensions & Spacing Tokens for FamDoc
 * Strictly mapped to Web Universal Design System (Apple Minimalist Scale)
 */
object Dimens {
    // Spacing Scale
    val Spacing2 = 2.dp
    val Spacing4 = 4.dp
    val Spacing6 = 6.dp
    val Spacing8 = 8.dp
    val Spacing10 = 10.dp
    val Spacing12 = 12.dp
    val Spacing14 = 14.dp
    val Spacing16 = 16.dp
    val Spacing18 = 18.dp
    val Spacing20 = 20.dp
    val Spacing24 = 24.dp
    val Spacing28 = 28.dp
    val Spacing32 = 32.dp
    val Spacing40 = 40.dp

    // Screen Padding
    val ScreenPaddingHorizontal = 16.dp
    val FormPaddingHorizontal = 20.dp
    val ScreenPaddingVertical = 16.dp

    // Component Heights (Strict Web Parity)
    val PrimaryButtonHeight = 48.dp        // --btn-height-lg: 48px
    val SecondaryButtonHeight = 42.dp      // --btn-height-md: 42px
    val CompactButtonHeight = 36.dp        // --btn-height-sm: 36px
    val AppBarHeight = 60.dp               // --appbar-height: 60px
    val BottomNavHeight = 72.dp            // --bottom-nav-height: 72px
    val SearchBarHeight = 44.dp
    val SidebarWidth = 310.dp              // --sidebar-width: 310px

    // Corner Radii Scale (Strict Apple Scale)
    val RadiusExtraSmall = 4.dp            // --radius-xs: 4px
    val RadiusSmall = 8.dp                 // --radius-sm: 8px
    val RadiusMedium = 12.dp               // --radius-md: 12px (Inputs, buttons)
    val RadiusLarge = 16.dp                // --radius-lg: 16px (Cards, containers)
    val RadiusExtraLarge = 20.dp           // --radius-xl: 20px (Auth cards, capacity)
    val Radius2ExtraLarge = 24.dp          // --radius-2xl: 24px (Sheets, modals)
    val RadiusPill = 28.dp                 // --radius-pill: 28px (Capsules, tabs)
    val RadiusFull = 999.dp

    // Borders & Elevations
    val BorderThin = 1.dp
    val BorderFocused = 1.5.dp
    val CardElevation = 1.5.dp
    val ModalElevation = 6.dp
}
