package com.famdoc.app.ui.theme

import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color

// =========================================================================
// FamDoc Universal Design Tokens (Web Parity: Royal Blue & Apple Minimalist)
// Follows 60/30/10 Rule: 60% Warm Neutral Canvas, 30% Surface/Text, 10% Accent
// =========================================================================

// --- Light Theme Core Tokens ---
val RoyalBluePrimary = Color(0xFF2563EB)          // Apple Refined Royal Blue (AAA Contrast)
val RoyalBlueHover = Color(0xFF1D4ED8)            // Blue 700
val RoyalBlueLight = Color(0xFF3B82F6)            // Blue 500
val RoyalBlueDark = Color(0xFF1E40AF)             // Blue 800
val RoyalBlueContainer = Color(0xFFEFF6FF)        // 8-12% Opacity Soft Blue Tint
val OnRoyalBlueContainer = Color(0xFF1D4ED8)      // High Contrast Deep Blue

// Canvas & Surfaces (Warm Off-White Canvas, Crisp White Surface)
val CanvasLinen = Color(0xFFFAFAFB)               // Warm Off-White Canvas (Never pure #FFFFFF)
val CardSurfaceLight = Color(0xFFFFFFFF)          // Crisp Pure White Surface
val SurfacePaperTintLight = Color(0xFFF4F4F6)     // Subtle Neutral Component Fill / Inputs
val SurfacePaperHoverLight = Color(0xFFEFEFF2)    // Interactive Card Hover
val SurfaceAlertInfoLight = Color(0xFFEFF6FF)     // Soft Blue Alert Container
val SurfaceNavGlassLight = Color(0xE0FAFAFB)      // 88% Glassmorphism Nav
val OverlayBgLight = Color(0x73111827)            // 45% Calm Backdrop Blur

// Typography (Apple Near-Black Hierarchy)
val TextInk = Color(0xFF111827)                   // Near-Black Primary Ink (Never pure #000000)
val TextInkMuted = Color(0xFF6B7280)              // Slate/Gray 500 Secondary (Ratio >= 4.5:1)
val TextInkTertiary = Color(0xFF9CA3AF)           // Muted Meta Text / Placeholders

// Borders & Specular Highlights
val BorderPaperLight = Color(0x0F000000)          // rgba(0, 0, 0, 0.06) Hairline Border
val BorderPaperDarkLight = Color(0x1F000000)      // rgba(0, 0, 0, 0.12)
val CardInnerHighlightLight = Color(0xE6FFFFFF)   // inset 0 1px 0 rgba(255, 255, 255, 0.9)
val CardGlowBorderLight = Color(0x1F2563EB)       // Subtle Blue Card Glow Border

// App Bar & Drawer Elevated Headers
val AppBarBgLight = Color(0xFFFFFFFF)
val AppBarTextLight = Color(0xFF111827)
val DrawerHeaderBgLight = Color(0xFFFFFFFF)
val DrawerHeaderTextLight = Color(0xFF111827)

// --- Dark Theme Core Tokens (Deep Neutral Charcoal #0B0B0F, Elevated #141419) ---
val DarkCharcoalCanvas = Color(0xFF0B0B0F)        // Deep Neutral Background (Never pure #000000)
val DarkCardSurface = Color(0xFF141419)           // Elevated Surface Card
val DarkPaperTint = Color(0xFF1C1C22)             // Component Surface Fill / Inputs
val DarkPaperHover = Color(0xFF24242C)            // Interactive Card Hover
val DarkAlertInfo = Color(0xFF0F172A)
val DarkNavGlass = Color(0xE0141419)

val DarkRoyalBluePrimary = Color(0xFF3B82F6)      // Refined Blue 500
val DarkRoyalBlueLight = Color(0xFF60A5FA)        // Blue 400
val DarkRoyalBlueHover = Color(0xFF60A5FA)        // Blue 400
val DarkRoyalBlueDark = Color(0xFF2563EB)         // Blue 600
val DarkRoyalBlueContainer = Color(0xFF1E293B)   // Slate 800 Deep Container
val OnDarkRoyalBlueContainer = Color(0xFF93C5FD)  // Light Blue Text

val DarkTextInk = Color(0xFFF5F5F7)               // Softened White Primary Ink
val DarkTextInkMuted = Color(0xFF9CA3AF)          // Slate/Gray 400 Muted Text (Ratio >= 4.5:1)
val DarkTextInkTertiary = Color(0xFF6B7280)

val DarkBorderPaper = Color(0xFF23232A)           // Subtle Dark Border
val DarkBorderPaperDark = Color(0xFF2F2F38)
val CardGlowBorderDark = Color(0x333B82F6)

val AppBarBgDark = Color(0xFF151C2C)
val AppBarTextDark = Color(0xFFF8FAFC)
val DrawerHeaderBgDark = Color(0xFF151C2C)
val DrawerHeaderTextDark = Color(0xFFF8FAFC)

// --- Shared Universal Brand Accents ---
val BrandAccent = Color(0xFFF59E0B)               // Warm Keepsake Amber
val BrandAccentLight = Color(0xFFFBBF24)          // Radiant Gold
val BrandAccentGlow = Color(0x40F59E0B)
val BrandSuccess = Color(0xFF22C55E)              // Muted Emerald Success
val BrandSuccessContainer = Color(0xFFECFDF5)
val BrandError = Color(0xFFEF4444)                // Crimson Alert / Warning Red
val BrandErrorContainer = Color(0xFFFEF2F2)
val BrandWarning = Color(0xFFF97316)              // Radiant Orange
val BrandPurple = Color(0xFF8B5CF6)               // Vault Violet

// Google Brand Colors for Multi-account Pooling
val GoogleBrandBlue = Color(0xFF4285F4)
val GoogleBrandGreen = Color(0xFF34A853)
val GoogleBrandYellow = Color(0xFFFBBC05)
val GoogleBrandRed = Color(0xFFEA4335)

// Storage Category Breakdown Colors (Exact Web Token Parity)
val CategoryVideoColor = Color(0xFFEC4899)         // Pink 500 / Videos
val CategoryImageColor = Color(0xFF0EA5E9)         // Sky 500 / Cyan Images
val CategoryPdfColor = Color(0xFFEF4444)           // Crimson / PDF Documents
val CategoryDocColor = Color(0xFF8B5CF6)           // Violet / Word & Docs
val CategorySheetColor = Color(0xFF0D9488)         // Teal / Spreadsheets
val CategoryTextColor = Color(0xFFF59E0B)          // Warm Amber / Text Notes
val CategoryOtherColor = Color(0xFF64748B)         // Slate / Other Files

val FolderColor = Color(0xFFD97706)                // Warm Keepsake Folder Amber

// Sync Status Tokens
val SyncingBg = Color(0xFFEFF6FF)
val SyncingText = Color(0xFF1D4ED8)
val SyncingBorder = Color(0xFFBFDBFE)

// Shimmer Tokens
val ShimmerBaseLight = Color(0xFFF4F4F6)
val ShimmerHighlightLight = Color(0xFFFFFFFF)
val ShimmerBaseDark = Color(0xFF182235)
val ShimmerHighlightDark = Color(0xFF22304A)

// Gradients
val PrimaryGradient = Brush.linearGradient(
    colors = listOf(RoyalBluePrimary, RoyalBlueLight)
)

val RoyalBlueGradient = Brush.linearGradient(
    colors = listOf(RoyalBluePrimary, RoyalBlueLight)
)

val HeroVaultGradient = Brush.verticalGradient(
    colors = listOf(Color(0xFF0B0B0F), Color(0xFF151C2C), Color(0xFF0F172A))
)

val KeepsakeGoldGradient = Brush.linearGradient(
    colors = listOf(Color(0xFFF59E0B), Color(0xFFD97706), Color(0xFFFBBF24))
)

// =========================================================================
// Backward Compatibility Mappings (Aliases for smooth refactoring)
// =========================================================================
val MintPrimary = RoyalBluePrimary
val MintPrimaryLight = RoyalBlueLight
val MintPrimaryDark = RoyalBlueDark
val MintSecondary = RoyalBluePrimary
val MintSecondaryContainer = RoyalBlueContainer
val MintBackground = CanvasLinen
val MintSurface = CardSurfaceLight
val MintSurfaceVariant = SurfacePaperTintLight
val MintTextPrimary = TextInk
val MintTextSecondary = TextInkMuted
val MintBorder = BorderPaperLight
val MintCardBorder = CardGlowBorderLight

val DarkAmoledBackground = DarkCharcoalCanvas
val DarkSurface = DarkCardSurface
val DarkSurfaceVariant = DarkPaperTint
val DarkCardBackground = DarkCardSurface
val DarkBorder = DarkBorderPaper
val DarkTextPrimary = DarkTextInk
val DarkTextSecondary = DarkTextInkMuted
val DarkPrimary = DarkRoyalBluePrimary
val DarkPrimaryLight = DarkRoyalBlueLight
val DarkPrimaryDark = AppBarBgDark
val DarkCardBorder = CardGlowBorderDark

val BrandPrimary = RoyalBluePrimary
val BrandPrimaryLight = RoyalBlueLight
val BrandPrimaryDark = RoyalBlueDark
val BrandSecondary = RoyalBluePrimary
val BrandSecondaryLight = RoyalBlueLight

val SurfaceLight = CardSurfaceLight
val BackgroundLight = CanvasLinen
val CardBackgroundLight = CardSurfaceLight
val TextPrimaryLight = TextInk
val TextSecondaryLight = TextInkMuted
val BorderLight = BorderPaperLight
val TintLight = SurfacePaperTintLight

val SurfaceDark = DarkCardSurface
val BackgroundDark = DarkCharcoalCanvas
val CardBackgroundDark = DarkCardSurface
val TextPrimaryDark = DarkTextInk
val TextSecondaryDark = DarkTextInkMuted
val BorderDark = DarkBorderPaper
val TintDark = DarkPaperTint
