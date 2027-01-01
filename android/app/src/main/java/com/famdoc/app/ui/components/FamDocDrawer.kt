package com.famdoc.app.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ExitToApp
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.famdoc.app.data.models.User
import com.famdoc.app.ui.animation.bounceClick
import com.famdoc.app.ui.animation.pulsingAura
import com.famdoc.app.ui.theme.*

@Composable
fun FamDocDrawer(
    currentUser: User?,
    currentRoute: String?,
    onNavigate: (String) -> Unit,
    onLogout: () -> Unit,
    onCloseDrawer: () -> Unit
) {
    val isDark = MaterialTheme.colorScheme.background == DarkCharcoalCanvas

    ModalDrawerSheet(
        modifier = Modifier.width(Dimens.SidebarWidth),
        drawerContainerColor = MaterialTheme.colorScheme.surface,
        drawerShape = RoundedCornerShape(
            topStart = 0.dp,
            bottomStart = 0.dp,
            topEnd = Dimens.Radius2ExtraLarge,
            bottomEnd = Dimens.Radius2ExtraLarge
        )
    ) {
        // Drawer Header Banner with Clean Surface & Profile Info (Web Parity)
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .background(if (isDark) AppBarBgDark else CardSurfaceLight)
                .border(
                    width = Dimens.BorderThin,
                    color = MaterialTheme.colorScheme.outline.copy(alpha = 0.35f),
                    shape = RoundedCornerShape(topEnd = Dimens.Radius2ExtraLarge)
                )
                .padding(Dimens.Spacing20)
        ) {
            Column {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        modifier = Modifier
                            .weight(1f)
                            .clickable {
                                onNavigate("profile")
                                onCloseDrawer()
                            }
                    ) {
                        Box(
                            modifier = Modifier
                                .size(50.dp)
                                .pulsingAura(auraColor = BrandAccent, maxRadiusDp = 8.dp)
                                .clip(CircleShape)
                                .background(
                                    Brush.linearGradient(
                                        colors = listOf(BrandAccent, BrandAccentLight)
                                    )
                                )
                                .border(2.dp, Color.White.copy(alpha = 0.9f), CircleShape),
                            contentAlignment = Alignment.Center
                        ) {
                            Text(
                                text = currentUser?.initials ?: "U",
                                style = MaterialTheme.typography.titleLarge.copy(
                                    fontWeight = FontWeight.ExtraBold,
                                    color = Color(0xFF0F172A)
                                )
                            )
                        }
                        Spacer(modifier = Modifier.width(Dimens.Spacing12))
                        Column {
                            Text(
                                text = currentUser?.username ?: "FamDoc User",
                                style = MaterialTheme.typography.titleMedium.copy(
                                    fontWeight = FontWeight.Bold,
                                    fontSize = 16.sp,
                                    letterSpacing = (-0.2).sp
                                ),
                                color = MaterialTheme.colorScheme.onSurface,
                                maxLines = 1
                            )
                            Spacer(modifier = Modifier.height(2.dp))
                            Surface(
                                shape = RoundedCornerShape(Dimens.RadiusSmall),
                                color = if (isDark) DarkRoyalBlueContainer else RoyalBlueContainer,
                                border = androidx.compose.foundation.BorderStroke(
                                    width = 1.dp,
                                    color = if (isDark) RoyalBluePrimary.copy(alpha = 0.4f) else SyncingBorder
                                )
                            ) {
                                Text(
                                    text = if (currentUser?.isAdmin == true) "Vault Administrator" else "Family Member",
                                    style = MaterialTheme.typography.bodySmall.copy(
                                        fontWeight = FontWeight.Bold,
                                        fontSize = 10.sp
                                    ),
                                    color = if (isDark) OnDarkRoyalBlueContainer else RoyalBluePrimary,
                                    modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp)
                                )
                            }
                        }
                    }

                    // Close Drawer Button
                    IconButton(
                        onClick = onCloseDrawer,
                        modifier = Modifier
                            .size(34.dp)
                            .bounceClick(scaleDown = 0.9f) { onCloseDrawer() }
                    ) {
                        Icon(
                            imageVector = Icons.Default.Close,
                            contentDescription = "Close navigation menu",
                            tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.size(18.dp)
                        )
                    }
                }

                Spacer(modifier = Modifier.height(Dimens.Spacing10))
                Text(
                    text = currentUser?.email ?: "",
                    style = MaterialTheme.typography.bodySmall.copy(fontSize = 12.sp),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1
                )
            }
        }

        Spacer(modifier = Modifier.height(Dimens.Spacing12))

        // Navigation Items (Web Parity: Active item has solid Royal Blue fill)
        DrawerItem("Dashboard", Icons.Default.Dashboard, currentRoute == "dashboard") {
            onNavigate("dashboard")
            onCloseDrawer()
        }
        DrawerItem("Shared Vault", Icons.Default.Folder, currentRoute == "vault") {
            onNavigate("vault")
            onCloseDrawer()
        }
        DrawerItem("Family Group", Icons.Default.People, currentRoute == "family") {
            onNavigate("family")
            onCloseDrawer()
        }
        DrawerItem("Cloud Storage & Quotas", Icons.Default.CloudQueue, currentRoute == "storage") {
            onNavigate("storage")
            onCloseDrawer()
        }
        DrawerItem("Recycle Bin", Icons.Default.Delete, currentRoute == "trash") {
            onNavigate("trash")
            onCloseDrawer()
        }
        DrawerItem("Profile & Security", Icons.Default.Person, currentRoute == "profile") {
            onNavigate("profile")
            onCloseDrawer()
        }

        // Appearance Mode Section
        val appConfig = com.famdoc.app.FamDocApplication.instance.appConfig
        val currentThemeMode by appConfig.themeMode.collectAsState()

        Column(
            modifier = Modifier.padding(horizontal = Dimens.Spacing16, vertical = Dimens.Spacing8)
        ) {
            Text(
                text = "APPEARANCE",
                style = MaterialTheme.typography.labelSmall.copy(
                    fontWeight = FontWeight.Bold,
                    letterSpacing = 1.sp,
                    fontSize = 10.sp
                ),
                color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.7f),
                modifier = Modifier.padding(start = 4.dp, bottom = 6.dp)
            )
            ThemeSelector(
                currentThemeMode = currentThemeMode,
                onThemeModeSelected = { mode ->
                    appConfig.setThemeMode(mode)
                }
            )
        }

        Spacer(modifier = Modifier.weight(1f))
        HorizontalDivider(
            color = MaterialTheme.colorScheme.outline.copy(alpha = 0.35f),
            modifier = Modifier.padding(horizontal = Dimens.Spacing16)
        )

        // Sign Out Action
        DrawerItem(
            title = "Sign Out",
            icon = Icons.AutoMirrored.Filled.ExitToApp,
            selected = false,
            color = MaterialTheme.colorScheme.error
        ) {
            onCloseDrawer()
            onLogout()
        }

        Spacer(modifier = Modifier.height(Dimens.Spacing16))
    }
}

@Composable
private fun DrawerItem(
    title: String,
    icon: ImageVector,
    selected: Boolean,
    color: Color = MaterialTheme.colorScheme.onSurface,
    onClick: () -> Unit
) {
    NavigationDrawerItem(
        icon = {
            Icon(
                imageVector = icon,
                contentDescription = title,
                tint = if (selected) Color.White else color
            )
        },
        label = {
            Text(
                text = title,
                color = if (selected) Color.White else color,
                fontWeight = if (selected) FontWeight.Bold else FontWeight.Medium,
                fontSize = 14.sp
            )
        },
        selected = selected,
        onClick = onClick,
        shape = RoundedCornerShape(Dimens.RadiusMedium),
        colors = NavigationDrawerItemDefaults.colors(
            selectedContainerColor = RoyalBluePrimary,
            unselectedContainerColor = Color.Transparent
        ),
        modifier = Modifier
            .padding(horizontal = Dimens.Spacing12, vertical = Dimens.Spacing2)
            .bounceClick(scaleDown = 0.97f)
    )
}
