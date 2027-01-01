package com.famdoc.app.ui.screens.auth

import androidx.compose.animation.*
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.famdoc.app.core.network.Resource
import com.famdoc.app.core.network.ServerStatus
import com.famdoc.app.ui.animation.bounceClick
import com.famdoc.app.ui.animation.staggeredEntrance
import com.famdoc.app.ui.components.FamDocCrest
import com.famdoc.app.ui.components.WakeupBanner
import com.famdoc.app.ui.theme.*
import com.famdoc.app.ui.viewmodel.AuthViewModel

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ForgotPasswordScreen(
    authViewModel: AuthViewModel,
    serverStatus: ServerStatus,
    isOffline: Boolean,
    onNavigateBackToLogin: () -> Unit
) {
    var email by remember { mutableStateOf("") }
    var otpCode by remember { mutableStateOf("") }
    var newPassword by remember { mutableStateOf("") }
    var confirmNewPassword by remember { mutableStateOf("") }

    var step by remember { mutableIntStateOf(1) } // 1: Request OTP, 2: Verify OTP, 3: Set New Password
    var localError by remember { mutableStateOf<String?>(null) }
    var successMessage by remember { mutableStateOf<String?>(null) }

    val resetState by authViewModel.passwordResetState.collectAsState()
    val scrollState = rememberScrollState()

    LaunchedEffect(resetState) {
        when (val state = resetState) {
            is Resource.Success<String> -> {
                when (step) {
                    1 -> {
                        step = 2
                        successMessage = "OTP sent to your email."
                    }
                    2 -> {
                        step = 3
                        successMessage = "OTP verified. Enter new password."
                    }
                    3 -> {
                        successMessage = "Password reset successfully! You can now log in."
                    }
                }
                authViewModel.clearAuthState()
            }
            is Resource.Error -> {
                localError = state.message
                authViewModel.clearAuthState()
            }
            else -> {}
        }
    }

    Scaffold(
        topBar = {
            TopAppBar(
                title = {},
                navigationIcon = {
                    IconButton(
                        onClick = onNavigateBackToLogin,
                        modifier = Modifier.bounceClick(scaleDown = 0.9f)
                    ) {
                        Icon(Icons.AutoMirrored.Filled.ArrowBack, contentDescription = "Back")
                    }
                },
                colors = TopAppBarDefaults.topAppBarColors(containerColor = Color.Transparent)
            )
        }
    ) { padding ->
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(padding)
                .verticalScroll(scrollState)
                .padding(horizontal = Dimens.FormPaddingHorizontal, vertical = Dimens.Spacing8),
            horizontalAlignment = Alignment.CenterHorizontally
        ) {
            WakeupBanner(serverStatus = serverStatus, isOffline = isOffline)

            // Elevated Auth Card Container (Web Parity: 24px radius, pure surface card)
            Card(
                modifier = Modifier
                    .fillMaxWidth()
                    .staggeredEntrance(index = 0)
                    .border(
                        width = Dimens.BorderThin,
                        color = MaterialTheme.colorScheme.outline.copy(alpha = 0.35f),
                        shape = RoundedCornerShape(Dimens.Radius2ExtraLarge)
                    ),
                shape = RoundedCornerShape(Dimens.Radius2ExtraLarge),
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                elevation = CardDefaults.cardElevation(defaultElevation = Dimens.CardElevation)
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = Dimens.Spacing20, vertical = Dimens.Spacing24),
                    horizontalAlignment = Alignment.CenterHorizontally
                ) {
                    FamDocCrest(size = 56.dp)

                    Spacer(modifier = Modifier.height(Dimens.Spacing16))

                    Text(
                        text = when (step) {
                            1 -> "Forgot Password"
                            2 -> "Verify OTP Code"
                            else -> "New Password"
                        },
                        style = MaterialTheme.typography.headlineMedium.copy(
                            fontWeight = FontWeight.ExtraBold,
                            fontSize = 24.sp,
                            letterSpacing = (-0.3).sp
                        ),
                        color = MaterialTheme.colorScheme.onSurface
                    )

                    Spacer(modifier = Modifier.height(Dimens.Spacing4))

                    Text(
                        text = when (step) {
                            1 -> "Enter your email to receive a recovery code"
                            2 -> "Enter the 6-digit OTP code sent to your email"
                            else -> "Create a new secure password for your account"
                        },
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant
                    )

                    Spacer(modifier = Modifier.height(Dimens.Spacing20))

                    // Error / Success Banners
                    val errorMessage = localError
                    AnimatedVisibility(
                        visible = errorMessage != null || successMessage != null,
                        enter = expandVertically() + fadeIn(),
                        exit = shrinkVertically() + fadeOut()
                    ) {
                        if (errorMessage != null) {
                            Card(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(bottom = Dimens.Spacing16),
                                shape = RoundedCornerShape(Dimens.RadiusMedium),
                                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer)
                            ) {
                                Row(
                                    modifier = Modifier.padding(Dimens.Spacing14),
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Icon(Icons.Default.ErrorOutline, contentDescription = null, tint = MaterialTheme.colorScheme.error)
                                    Spacer(modifier = Modifier.width(Dimens.Spacing10))
                                    Text(
                                        text = errorMessage,
                                        style = MaterialTheme.typography.bodySmall.copy(fontWeight = FontWeight.Medium),
                                        color = MaterialTheme.colorScheme.onErrorContainer
                                    )
                                }
                            }
                        } else if (successMessage != null) {
                            Card(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(bottom = Dimens.Spacing16),
                                shape = RoundedCornerShape(Dimens.RadiusMedium),
                                colors = CardDefaults.cardColors(containerColor = RoyalBlueContainer)
                            ) {
                                Row(
                                    modifier = Modifier.padding(Dimens.Spacing14),
                                    verticalAlignment = Alignment.CenterVertically
                                ) {
                                    Icon(Icons.Default.CheckCircle, contentDescription = null, tint = RoyalBluePrimary)
                                    Spacer(modifier = Modifier.width(Dimens.Spacing10))
                                    Text(
                                        text = successMessage!!,
                                        style = MaterialTheme.typography.bodySmall.copy(fontWeight = FontWeight.Medium),
                                        color = MaterialTheme.colorScheme.onSurface
                                    )
                                }
                            }
                        }
                    }

                    when (step) {
                        1 -> {
                            Column(modifier = Modifier.fillMaxWidth()) {
                                Text(
                                    text = "Email Address",
                                    style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.onSurface,
                                    modifier = Modifier.padding(bottom = Dimens.Spacing4)
                                )
                                OutlinedTextField(
                                    value = email,
                                    onValueChange = { email = it; localError = null },
                                    placeholder = { Text("you@example.com", color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f)) },
                                    singleLine = true,
                                    shape = RoundedCornerShape(Dimens.RadiusMedium),
                                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Email),
                                    colors = OutlinedTextFieldDefaults.colors(
                                        focusedContainerColor = MaterialTheme.colorScheme.surfaceVariant,
                                        unfocusedContainerColor = MaterialTheme.colorScheme.surfaceVariant,
                                        focusedBorderColor = RoyalBluePrimary,
                                        unfocusedBorderColor = MaterialTheme.colorScheme.outline.copy(alpha = 0.35f)
                                    ),
                                    modifier = Modifier.fillMaxWidth()
                                )
                            }

                            Spacer(modifier = Modifier.height(Dimens.Spacing24))

                            val isLoading = resetState is Resource.Loading
                            Button(
                                onClick = {
                                    if (email.isNotBlank()) {
                                        authViewModel.requestPasswordReset(email.trim())
                                    }
                                },
                                enabled = email.isNotBlank() && !isLoading,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .height(Dimens.PrimaryButtonHeight)
                                    .bounceClick(scaleDown = 0.96f),
                                shape = RoundedCornerShape(Dimens.RadiusMedium),
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = RoyalBluePrimary,
                                    contentColor = Color.White
                                )
                            ) {
                                if (isLoading) {
                                    CircularProgressIndicator(
                                        modifier = Modifier.size(22.dp),
                                        color = Color.White,
                                        strokeWidth = 2.5.dp
                                    )
                                } else {
                                    Icon(
                                        imageVector = Icons.Default.Send,
                                        contentDescription = null,
                                        modifier = Modifier.size(18.dp)
                                    )
                                    Spacer(modifier = Modifier.width(Dimens.Spacing8))
                                    Text("Send Verification Code", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                                }
                            }
                        }

                        2 -> {
                            Column(modifier = Modifier.fillMaxWidth()) {
                                Text(
                                    text = "6-Digit OTP Code",
                                    style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.onSurface,
                                    modifier = Modifier.padding(bottom = Dimens.Spacing4)
                                )
                                OutlinedTextField(
                                    value = otpCode,
                                    onValueChange = { if (it.length <= 6) { otpCode = it; localError = null } },
                                    placeholder = { Text("123456", color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.5f)) },
                                    singleLine = true,
                                    textStyle = MaterialTheme.typography.titleMedium.copy(
                                        fontFamily = FontFamily.Monospace,
                                        fontWeight = FontWeight.Bold,
                                        letterSpacing = 4.sp
                                    ),
                                    shape = RoundedCornerShape(Dimens.RadiusMedium),
                                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                                    colors = OutlinedTextFieldDefaults.colors(
                                        focusedContainerColor = MaterialTheme.colorScheme.surfaceVariant,
                                        unfocusedContainerColor = MaterialTheme.colorScheme.surfaceVariant,
                                        focusedBorderColor = BrandAccent,
                                        unfocusedBorderColor = MaterialTheme.colorScheme.outline.copy(alpha = 0.35f)
                                    ),
                                    modifier = Modifier.fillMaxWidth()
                                )
                            }

                            Spacer(modifier = Modifier.height(Dimens.Spacing24))

                            val isLoading = resetState is Resource.Loading
                            Button(
                                onClick = {
                                    if (otpCode.length == 6) {
                                        authViewModel.verifyResetOTP(email.trim(), otpCode.trim())
                                    }
                                },
                                enabled = otpCode.length == 6 && !isLoading,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .height(Dimens.PrimaryButtonHeight)
                                    .bounceClick(scaleDown = 0.96f),
                                shape = RoundedCornerShape(Dimens.RadiusMedium),
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = RoyalBluePrimary,
                                    contentColor = Color.White
                                )
                            ) {
                                if (isLoading) {
                                    CircularProgressIndicator(
                                        modifier = Modifier.size(22.dp),
                                        color = Color.White,
                                        strokeWidth = 2.5.dp
                                    )
                                } else {
                                    Text("Verify OTP", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                                }
                            }
                        }

                        3 -> {
                            Column(modifier = Modifier.fillMaxWidth()) {
                                Text(
                                    text = "New Password",
                                    style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.onSurface,
                                    modifier = Modifier.padding(bottom = Dimens.Spacing4)
                                )
                                OutlinedTextField(
                                    value = newPassword,
                                    onValueChange = { newPassword = it; localError = null },
                                    placeholder = { Text("At least 8 chars, 1 uppercase & 1 number", color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f)) },
                                    visualTransformation = PasswordVisualTransformation(),
                                    singleLine = true,
                                    shape = RoundedCornerShape(Dimens.RadiusMedium),
                                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                                    colors = OutlinedTextFieldDefaults.colors(
                                        focusedContainerColor = MaterialTheme.colorScheme.surfaceVariant,
                                        unfocusedContainerColor = MaterialTheme.colorScheme.surfaceVariant,
                                        focusedBorderColor = RoyalBluePrimary,
                                        unfocusedBorderColor = MaterialTheme.colorScheme.outline.copy(alpha = 0.35f)
                                    ),
                                    modifier = Modifier.fillMaxWidth()
                                )
                            }

                            Spacer(modifier = Modifier.height(Dimens.Spacing14))

                            Column(modifier = Modifier.fillMaxWidth()) {
                                Text(
                                    text = "Confirm New Password",
                                    style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.Bold),
                                    color = MaterialTheme.colorScheme.onSurface,
                                    modifier = Modifier.padding(bottom = Dimens.Spacing4)
                                )
                                OutlinedTextField(
                                    value = confirmNewPassword,
                                    onValueChange = { confirmNewPassword = it; localError = null },
                                    placeholder = { Text("Re-enter your new password", color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.6f)) },
                                    visualTransformation = PasswordVisualTransformation(),
                                    singleLine = true,
                                    shape = RoundedCornerShape(Dimens.RadiusMedium),
                                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                                    colors = OutlinedTextFieldDefaults.colors(
                                        focusedContainerColor = MaterialTheme.colorScheme.surfaceVariant,
                                        unfocusedContainerColor = MaterialTheme.colorScheme.surfaceVariant,
                                        focusedBorderColor = RoyalBluePrimary,
                                        unfocusedBorderColor = MaterialTheme.colorScheme.outline.copy(alpha = 0.35f)
                                    ),
                                    modifier = Modifier.fillMaxWidth()
                                )
                            }

                            Spacer(modifier = Modifier.height(Dimens.Spacing24))

                            val isLoading = resetState is Resource.Loading
                            Button(
                                onClick = {
                                    when {
                                        newPassword.length < 8 -> localError = "Password must be at least 8 characters."
                                        !newPassword.any { it.isUpperCase() } -> localError = "Password must contain an uppercase letter."
                                        !newPassword.any { it.isDigit() } -> localError = "Password must contain a number."
                                        newPassword != confirmNewPassword -> localError = "Passwords do not match."
                                        else -> {
                                            localError = null
                                            authViewModel.confirmPasswordReset(email.trim(), otpCode.trim(), newPassword)
                                        }
                                    }
                                },
                                enabled = newPassword.isNotBlank() && confirmNewPassword.isNotBlank() && !isLoading,
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .height(Dimens.PrimaryButtonHeight)
                                    .bounceClick(scaleDown = 0.96f),
                                shape = RoundedCornerShape(Dimens.RadiusMedium),
                                colors = ButtonDefaults.buttonColors(
                                    containerColor = RoyalBluePrimary,
                                    contentColor = Color.White
                                )
                            ) {
                                if (isLoading) {
                                    CircularProgressIndicator(
                                        modifier = Modifier.size(22.dp),
                                        color = Color.White,
                                        strokeWidth = 2.5.dp
                                    )
                                } else {
                                    Text("Reset Password", fontWeight = FontWeight.Bold, fontSize = 15.sp)
                                }
                            }
                        }
                    }

                    Spacer(modifier = Modifier.height(Dimens.Spacing20))

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.Center,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text(
                            "Remember your credentials?",
                            style = MaterialTheme.typography.bodyMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant
                        )
                        Spacer(modifier = Modifier.width(Dimens.Spacing4))
                        TextButton(onClick = onNavigateBackToLogin) {
                            Text(
                                "Back to Log In",
                                fontWeight = FontWeight.Bold,
                                color = RoyalBluePrimary
                            )
                        }
                    }
                }
            }
        }
    }
}
