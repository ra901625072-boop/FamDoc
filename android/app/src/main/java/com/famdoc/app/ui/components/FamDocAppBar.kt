package com.famdoc.app.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.LightMode
import androidx.compose.material.icons.filled.Menu
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.famdoc.app.FamDocApplication
import com.famdoc.app.core.config.AppThemeMode
import com.famdoc.app.ui.animation.bounceClick
import com.famdoc.app.ui.theme.*

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun FamDocAppBar(
    title: String,
    subtitle: String? = null,
    navigationIcon: ImageVector? = Icons.Default.Menu,
    onNavigationClick: (() -> Unit)? = null,
    showBrandBadge: Boolean = false,
    showQuickThemeToggle: Boolean = true,
    showConnectionDot: Boolean = true,
    actions: @Composable RowScope.() -> Unit = {}
) {
    val isDark = MaterialTheme.colorScheme.background == DarkCharcoalCanvas
    val appConfig = FamDocApplication.instance.appConfig
    val currentThemeMode by appConfig.themeMode.collectAsState()

    TopAppBar(
        title = {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                modifier = Modifier.padding(vertical = 2.dp)
            ) {
                if (showBrandBadge) {
                    FamDocBadge(size = 30.dp)
                    Spacer(modifier = Modifier.width(Dimens.Spacing10))
                }
                Column {
                    if (title == "FamDoc Vault" || title == "FamDoc") {
                        val brandAnnotated = buildAnnotatedString {
                            withStyle(
                                SpanStyle(
                                    color = MaterialTheme.colorScheme.onSurface,
                                    fontWeight = FontWeight.ExtraBold,
                                    fontSize = 18.sp,
                                    letterSpacing = (-0.3).sp
                                )
                            ) {
                                append("Fam")
                            }
                            withStyle(
                                SpanStyle(
                                    color = if (isDark) Color(0xFF60A5FA) else RoyalBluePrimary,
                                    fontWeight = FontWeight.ExtraBold,
                                    fontSize = 18.sp,
                                    letterSpacing = (-0.3).sp
                                )
                            ) {
                                append("Doc")
                            }
                        }
                        Text(text = brandAnnotated, maxLines = 1)
                        Text(
                            text = subtitle ?: "Keepsake Vault",
                            style = MaterialTheme.typography.bodySmall.copy(
                                fontWeight = FontWeight.Normal,
                                fontSize = 11.sp
                            ),
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1
                        )
                    } else {
                        Text(
                            text = title,
                            style = MaterialTheme.typography.titleLarge.copy(
                                fontWeight = FontWeight.Bold,
                                fontSize = 18.sp,
                                letterSpacing = (-0.2).sp
                            ),
                            color = MaterialTheme.colorScheme.onSurface,
                            maxLines = 1
                        )
                        if (!subtitle.isNullOrBlank()) {
                            Text(
                                text = subtitle,
                                style = MaterialTheme.typography.bodySmall.copy(
                                    fontWeight = FontWeight.Normal,
                                    fontSize = 11.sp
                                ),
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1
                            )
                        }
                    }
                }
            }
        },
        navigationIcon = {
            if (navigationIcon != null && onNavigationClick != null) {
                IconButton(
                    onClick = onNavigationClick,
                    modifier = Modifier.bounceClick(scaleDown = 0.9f) { onNavigationClick() }
                ) {
                    Icon(
                        imageVector = navigationIcon,
                        contentDescription = "Navigation Menu",
                        tint = MaterialTheme.colorScheme.onSurface
                    )
                }
            }
        },
        actions = {
            // Live Connection Dot (Web Parity)
            if (showConnectionDot) {
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .clip(CircleShape)
                        .background(BrandSuccess)
                )
                Spacer(modifier = Modifier.width(Dimens.Spacing8))
            }

            // Quick Theme Switcher Pill (Web Header Parity)
            if (showQuickThemeToggle) {
                IconButton(
                    onClick = {
                        val nextMode = when (currentThemeMode) {
                            AppThemeMode.LIGHT -> AppThemeMode.DARK
                            AppThemeMode.DARK -> AppThemeMode.LIGHT
                            AppThemeMode.SYSTEM -> if (isDark) AppThemeMode.LIGHT else AppThemeMode.DARK
                        }
                        appConfig.setThemeMode(nextMode)
                    },
                    modifier = Modifier.bounceClick(scaleDown = 0.9f) {
                        val nextMode = when (currentThemeMode) {
                            AppThemeMode.LIGHT -> AppThemeMode.DARK
                            AppThemeMode.DARK -> AppThemeMode.LIGHT
                            AppThemeMode.SYSTEM -> if (isDark) AppThemeMode.LIGHT else AppThemeMode.DARK
                        }
                        appConfig.setThemeMode(nextMode)
                    }
                ) {
                    Icon(
                        imageVector = if (isDark) Icons.Default.LightMode else Icons.Default.DarkMode,
                        contentDescription = "Toggle Theme",
                        tint = if (isDark) BrandAccent else RoyalBluePrimary,
                        modifier = Modifier.size(20.dp)
                    )
                }
            }

            actions()
        },
        colors = TopAppBarDefaults.topAppBarColors(
            containerColor = MaterialTheme.colorScheme.surface,
            titleContentColor = MaterialTheme.colorScheme.onSurface,
            navigationIconContentColor = MaterialTheme.colorScheme.onSurface,
            actionIconContentColor = MaterialTheme.colorScheme.onSurface
        ),
        modifier = Modifier
            .fillMaxWidth()
            .border(
                width = Dimens.BorderThin,
                color = MaterialTheme.colorScheme.outline.copy(alpha = 0.35f),
                shape = RectangleShape
            )
    )
}
