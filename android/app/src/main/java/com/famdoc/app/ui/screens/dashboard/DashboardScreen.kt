package com.famdoc.app.ui.screens.dashboard

import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.InsertDriveFile
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.famdoc.app.core.network.Resource
import com.famdoc.app.core.network.ServerStatus
import com.famdoc.app.core.utils.DateFormatter
import com.famdoc.app.core.utils.FileUtils
import com.famdoc.app.data.models.DashboardStats
import com.famdoc.app.data.models.User
import com.famdoc.app.ui.animation.bounceClick
import com.famdoc.app.ui.animation.rotatingRefresh
import com.famdoc.app.ui.animation.staggeredEntrance
import com.famdoc.app.ui.components.*
import com.famdoc.app.ui.theme.*
import com.famdoc.app.ui.viewmodel.DashboardViewModel

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DashboardScreen(
    dashboardViewModel: DashboardViewModel,
    currentUser: User?,
    serverStatus: ServerStatus,
    isOffline: Boolean,
    onOpenDrawer: () -> Unit,
    onNavigateToVault: () -> Unit,
    onNavigateToFamily: () -> Unit,
    onNavigateToStorage: () -> Unit,
    onNavigateToFilePreview: (fileId: Int, filename: String, fileType: String) -> Unit
) {
    val statsState by dashboardViewModel.statsState.collectAsState()

    LaunchedEffect(Unit) {
        dashboardViewModel.loadStats()
    }

    Scaffold(
        topBar = {
            FamDocAppBar(
                title = "FamDoc Vault",
                subtitle = "Good day, ${currentUser?.username ?: "Family"}",
                navigationIcon = Icons.Default.Menu,
                onNavigationClick = onOpenDrawer,
                showBrandBadge = true,
                actions = {
                    IconButton(
                        onClick = { dashboardViewModel.loadStats() },
                        modifier = Modifier.bounceClick(scaleDown = 0.9f) { dashboardViewModel.loadStats() }
                    ) {
                        Icon(
                            imageVector = Icons.Default.Refresh,
                            contentDescription = "Refresh",
                            tint = MaterialTheme.colorScheme.onSurface,
                            modifier = Modifier.rotatingRefresh(isRotating = statsState is Resource.Loading)
                        )
                    }
                }
            )
        }
    ) { padding ->
        Column(modifier = Modifier.fillMaxSize().padding(padding)) {
            WakeupBanner(serverStatus = serverStatus, isOffline = isOffline)

            when (val state = statsState) {
                is Resource.Loading -> {
                    LoadingSkeletonView(itemCount = 4)
                }

                is Resource.Error -> {
                    ErrorRetryView(
                        message = state.message,
                        onRetry = { dashboardViewModel.loadStats() }
                    )
                }

                is Resource.Success -> {
                    DashboardContent(
                        stats = state.data,
                        currentUser = currentUser,
                        onNavigateToVault = onNavigateToVault,
                        onNavigateToFamily = onNavigateToFamily,
                        onNavigateToStorage = onNavigateToStorage,
                        onNavigateToFilePreview = onNavigateToFilePreview
                    )
                }

                Resource.Idle -> {}
            }
        }
    }
}

@Composable
private fun DashboardContent(
    stats: DashboardStats,
    currentUser: User?,
    onNavigateToVault: () -> Unit,
    onNavigateToFamily: () -> Unit,
    onNavigateToStorage: () -> Unit,
    onNavigateToFilePreview: (fileId: Int, filename: String, fileType: String) -> Unit
) {
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = Dimens.ScreenPaddingHorizontal, vertical = Dimens.Spacing16),
        verticalArrangement = Arrangement.spacedBy(Dimens.Spacing16)
    ) {
        // 0. Top Hero Greeting & Hero Action Button (Web Parity)
        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .staggeredEntrance(index = 0)
            ) {
                Text(
                    text = "Good day, ${currentUser?.username ?: "Family"} 👋",
                    style = MaterialTheme.typography.headlineSmall.copy(
                        fontWeight = FontWeight.ExtraBold,
                        fontSize = 22.sp,
                        letterSpacing = (-0.3).sp
                    ),
                    color = MaterialTheme.colorScheme.onBackground
                )
                Spacer(modifier = Modifier.height(Dimens.Spacing4))
                Text(
                    text = "Your family keepsake vault is protected and active.",
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )

                Spacer(modifier = Modifier.height(Dimens.Spacing16))

                // Hero CTA: "+ Upload Document" (Web Parity: Royal Blue 48dp CTA)
                Button(
                    onClick = onNavigateToVault,
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(Dimens.PrimaryButtonHeight)
                        .bounceClick(scaleDown = 0.97f, onClick = onNavigateToVault),
                    shape = RoundedCornerShape(Dimens.RadiusFull),
                    colors = ButtonDefaults.buttonColors(
                        containerColor = RoyalBluePrimary,
                        contentColor = Color.White
                    ),
                    elevation = ButtonDefaults.buttonElevation(defaultElevation = 2.dp)
                ) {
                    Icon(
                        imageVector = Icons.Default.Add,
                        contentDescription = null,
                        modifier = Modifier.size(18.dp)
                    )
                    Spacer(modifier = Modifier.width(Dimens.Spacing8))
                    Text(
                        text = "Upload Document",
                        fontWeight = FontWeight.Bold,
                        fontSize = 15.sp
                    )
                }

                Spacer(modifier = Modifier.height(Dimens.Spacing12))

                // Quick Action Filter / Nav Pills Row (Web Parity)
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .horizontalScroll(rememberScrollState()),
                    horizontalArrangement = Arrangement.spacedBy(Dimens.Spacing8)
                ) {
                    ActionPill(
                        icon = Icons.Default.CreateNewFolder,
                        label = "New Folder",
                        onClick = onNavigateToVault
                    )
                    ActionPill(
                        icon = Icons.Default.PersonAdd,
                        label = "Invite Member",
                        onClick = onNavigateToFamily
                    )
                    ActionPill(
                        icon = Icons.Default.CloudQueue,
                        label = "Storage Pool",
                        onClick = onNavigateToStorage
                    )
                }
            }
        }

        // 1. Statistics Cards Grid (4 Cards: 2x2 layout, Web Parity Colors)
        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .staggeredEntrance(index = 1),
                verticalArrangement = Arrangement.spacedBy(Dimens.Spacing10)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(Dimens.Spacing10)
                ) {
                    StatCard(
                        title = "Total Files",
                        value = stats.totalFiles.toString(),
                        icon = Icons.AutoMirrored.Filled.InsertDriveFile,
                        iconColor = RoyalBluePrimary,
                        modifier = Modifier.weight(1f),
                        onClick = onNavigateToVault
                    )
                    StatCard(
                        title = "Folders",
                        value = stats.totalFolders.toString(),
                        icon = Icons.Default.Folder,
                        iconColor = BrandAccent,
                        modifier = Modifier.weight(1f),
                        onClick = onNavigateToVault
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(Dimens.Spacing10)
                ) {
                    StatCard(
                        title = "Space Used",
                        value = FileUtils.formatBytes(stats.totalSizeBytes),
                        icon = Icons.Default.Storage,
                        iconColor = BrandSecondary,
                        modifier = Modifier.weight(1f),
                        onClick = onNavigateToStorage
                    )
                    StatCard(
                        title = "Members",
                        value = stats.totalMembers.toString(),
                        icon = Icons.Default.People,
                        iconColor = Color(0xFF10B981), // Emerald
                        modifier = Modifier.weight(1f),
                        onClick = onNavigateToFamily
                    )
                }
            }
        }

        // 2. Storage Category Distribution Breakdown Card (Web Parity)
        item {
            val totalBytes = stats.storageQuotaBytes.coerceAtLeast(1L)
            val usedBytes = stats.totalSizeBytes
            val percentUsed = ((usedBytes.toFloat() / totalBytes) * 100).toInt().coerceIn(0, 100)

            Card(
                modifier = Modifier
                    .fillMaxWidth()
                    .staggeredEntrance(index = 2)
                    .border(
                        Dimens.BorderThin,
                        MaterialTheme.colorScheme.outline.copy(alpha = 0.25f),
                        RoundedCornerShape(Dimens.RadiusLarge)
                    ),
                shape = RoundedCornerShape(Dimens.RadiusLarge),
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                elevation = CardDefaults.cardElevation(defaultElevation = 1.dp)
            ) {
                Column(modifier = Modifier.padding(Dimens.Spacing16)) {
                    // Header
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Box(
                                modifier = Modifier
                                    .size(36.dp)
                                    .clip(RoundedCornerShape(Dimens.RadiusMedium))
                                    .background(RoyalBlueContainer),
                                contentAlignment = Alignment.Center
                            ) {
                                Icon(
                                    Icons.Default.PieChart,
                                    contentDescription = null,
                                    tint = RoyalBluePrimary,
                                    modifier = Modifier.size(20.dp)
                                )
                            }
                            Spacer(modifier = Modifier.width(Dimens.Spacing10))
                            Column {
                                Text(
                                    text = "Storage Breakdown",
                                    style = MaterialTheme.typography.titleMedium.copy(fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.onSurface
                                )
                                Text(
                                    text = "${FileUtils.formatBytes(usedBytes)} of ${FileUtils.formatBytes(totalBytes)} ($percentUsed%)",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant
                                )
                            }
                        }
                        Surface(
                            shape = RoundedCornerShape(Dimens.RadiusFull),
                            color = RoyalBlueContainer,
                            onClick = onNavigateToStorage,
                            modifier = Modifier.bounceClick(scaleDown = 0.92f, onClick = onNavigateToStorage)
                        ) {
                            Row(
                                modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Text(
                                    text = "Pool →",
                                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Bold),
                                    color = RoyalBluePrimary
                                )
                            }
                        }
                    }

                    Spacer(modifier = Modifier.height(Dimens.Spacing16))

                    // Multi-segment Colored Category Progress Bar (Web Tokens: Videos #EC4899, Images #0EA5E9, PDFs #EF4444, Docs #8B5CF6)
                    val breakdown = stats.storageBreakdown ?: emptyMap()
                    val categories = listOf(
                        Triple("video", "Videos", CategoryVideoColor),
                        Triple("image", "Images", CategoryImageColor),
                        Triple("pdf", "PDFs", CategoryPdfColor),
                        Triple("document", "Docs", CategoryDocColor),
                        Triple("sheet", "Sheets", CategorySheetColor),
                        Triple("text", "Text", CategoryTextColor),
                        Triple("other", "Other", CategoryOtherColor)
                    )

                    var animationTrigger by remember { mutableStateOf(false) }
                    LaunchedEffect(Unit) { animationTrigger = true }

                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(10.dp)
                            .clip(RoundedCornerShape(5.dp))
                            .background(MaterialTheme.colorScheme.surfaceVariant)
                    ) {
                        var totalWeight = 0f
                        categories.forEach { (key, _, color) ->
                            val catSize = breakdown[key]?.size ?: 0L
                            if (catSize > 0) {
                                val weight = (catSize.toFloat() / totalBytes).coerceIn(0.01f, 1f)
                                val animatedWeight by animateFloatAsState(
                                    targetValue = if (animationTrigger) weight else 0f,
                                    animationSpec = tween(1000, easing = FastOutSlowInEasing),
                                    label = "catWeight_$key"
                                )
                                if (animatedWeight > 0f) {
                                    totalWeight += animatedWeight
                                    Box(
                                        modifier = Modifier
                                            .weight(animatedWeight)
                                            .fillMaxHeight()
                                            .background(color)
                                    )
                                }
                            }
                        }
                        val remaining = (1f - totalWeight).coerceAtLeast(0.001f)
                        Box(
                            modifier = Modifier
                                .weight(remaining)
                                .fillMaxHeight()
                                .background(Color.Transparent)
                        )
                    }

                    Spacer(modifier = Modifier.height(Dimens.Spacing14))

                    // 2-Column Category Chips Grid
                    Column(verticalArrangement = Arrangement.spacedBy(Dimens.Spacing6)) {
                        for (i in categories.indices step 2) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(Dimens.Spacing8)
                            ) {
                                CategoryChip(
                                    label = categories[i].second,
                                    color = categories[i].third,
                                    sizeBytes = breakdown[categories[i].first]?.size ?: 0L,
                                    count = breakdown[categories[i].first]?.count ?: 0,
                                    modifier = Modifier.weight(1f)
                                )
                                if (i + 1 < categories.size) {
                                    CategoryChip(
                                        label = categories[i + 1].second,
                                        color = categories[i + 1].third,
                                        sizeBytes = breakdown[categories[i + 1].first]?.size ?: 0L,
                                        count = breakdown[categories[i + 1].first]?.count ?: 0,
                                        modifier = Modifier.weight(1f)
                                    )
                                } else {
                                    Spacer(modifier = Modifier.weight(1f))
                                }
                            }
                        }
                    }
                }
            }
        }

        // 3. Recent Uploads Header & List
        item {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .staggeredEntrance(index = 3),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = "Recent Vault Uploads",
                    style = MaterialTheme.typography.titleMedium.copy(
                        fontWeight = FontWeight.Bold,
                        fontSize = 17.sp
                    ),
                    color = MaterialTheme.colorScheme.onBackground
                )
                TextButton(
                    onClick = onNavigateToVault,
                    modifier = Modifier.bounceClick(scaleDown = 0.95f, onClick = onNavigateToVault)
                ) {
                    Text(
                        "View All →",
                        fontWeight = FontWeight.Bold,
                        color = RoyalBluePrimary
                    )
                }
            }
        }

        if (stats.recentUploads.isEmpty()) {
            item {
                Card(
                    modifier = Modifier
                        .fillMaxWidth()
                        .staggeredEntrance(index = 4),
                    shape = RoundedCornerShape(Dimens.RadiusLarge),
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                    border = CardDefaults.outlinedCardBorder()
                ) {
                    Text(
                        text = "No files uploaded yet. Add your first family document in the Vault.",
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.padding(Dimens.Spacing20)
                    )
                }
            }
        } else {
            items(
                items = stats.recentUploads,
                key = { "recent_file_${it.id}" },
                contentType = { "file" }
            ) { file ->
                FileItemRow(
                    file = file,
                    modifier = Modifier.animateItem(),
                    onClick = { onNavigateToFilePreview(file.id, file.filename, file.fileType) },
                    onLongClick = {},
                    onMoreClick = { onNavigateToFilePreview(file.id, file.filename, file.fileType) }
                )
            }
        }

        item { Spacer(modifier = Modifier.height(Dimens.Spacing24)) }
    }
}

@Composable
private fun ActionPill(
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    label: String,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(Dimens.RadiusFull),
        color = MaterialTheme.colorScheme.surface,
        border = androidx.compose.foundation.BorderStroke(
            width = Dimens.BorderThin,
            color = MaterialTheme.colorScheme.outline.copy(alpha = 0.25f)
        ),
        shadowElevation = 0.5.dp,
        modifier = Modifier.bounceClick(scaleDown = 0.95f, onClick = onClick)
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = RoyalBluePrimary,
                modifier = Modifier.size(16.dp)
            )
            Spacer(modifier = Modifier.width(6.dp))
            Text(
                text = label,
                style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                color = MaterialTheme.colorScheme.onSurface
            )
        }
    }
}

@Composable
private fun CategoryChip(
    label: String,
    color: Color,
    sizeBytes: Long,
    count: Int,
    modifier: Modifier = Modifier
) {
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(Dimens.RadiusMedium),
        color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.5f)
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Box(
                modifier = Modifier
                    .size(8.dp)
                    .clip(CircleShape)
                    .background(color)
            )
            Spacer(modifier = Modifier.width(6.dp))
            Column {
                Text(
                    text = label,
                    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.Bold),
                    color = MaterialTheme.colorScheme.onSurface,
                    maxLines = 1
                )
                Text(
                    text = "${FileUtils.formatBytes(sizeBytes)} ($count)",
                    style = MaterialTheme.typography.bodySmall.copy(fontSize = 10.sp),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1
                )
            }
        }
    }
}
