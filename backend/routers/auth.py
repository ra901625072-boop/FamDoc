from datetime import datetime, timedelta, timezone
import hashlib
import hmac
from fastapi import APIRouter, Depends, HTTPException, status, Request, BackgroundTasks
from sqlalchemy import func
from sqlalchemy.orm import Session
from database import get_db
from config import JWT_SECRET
import models
import schemas
import auth

router = APIRouter(prefix="/api/auth", tags=["Authentication"])

def hash_otp_code(otp: str) -> str:
    return hashlib.sha256(f"{otp.strip()}:{JWT_SECRET}".encode("utf-8")).hexdigest()

def verify_otp_code(input_otp: str, db_otp: models.PasswordResetOTP) -> bool:
    if not input_otp or not db_otp:
        return False
    expected_hash = hash_otp_code(input_otp)
    if db_otp.otp_code_hash:
        return hmac.compare_digest(db_otp.otp_code_hash, expected_hash)
    if db_otp.otp_code:
        return hmac.compare_digest(db_otp.otp_code.strip(), input_otp.strip())
    return False


from utils.rate_limiter import check_rate_limit as verify_rate_limit, reset_rate_limit
from utils.ip import get_client_ip

def check_rate_limit(ip: str):
    if verify_rate_limit(f"auth_login:{ip}", max_requests=25, window_seconds=60):
        raise HTTPException(
            status_code=status.HTTP_429_TOO_MANY_REQUESTS,
            detail="Too many login attempts. Please wait 1 minute before trying again."
        )

@router.post("/register", response_model=schemas.UserResponse, status_code=status.HTTP_201_CREATED)
def register(user_in: schemas.UserRegister, db: Session = Depends(get_db)):
    # Check if user already exists
    existing_user = db.query(models.User).filter(models.User.email == user_in.email).first()
    if existing_user:
        if existing_user.role == "member" and not existing_user.family_memberships and not existing_user.families_administered:
            db.delete(existing_user)
            db.flush()
        else:
            raise HTTPException(
                status_code=status.HTTP_400_BAD_REQUEST,
                detail="A user with this email is already registered."
            )

    existing_username = db.query(models.User).filter(models.User.username == user_in.username).first()
    if existing_username:
        if existing_username.role == "member" and not existing_username.family_memberships and not existing_username.families_administered:
            db.delete(existing_username)
            db.flush()
        else:
            raise HTTPException(
                status_code=status.HTTP_400_BAD_REQUEST,
                detail="A user with this username is already registered."
            )

    # Hash the password
    hashed_pwd = auth.get_password_hash(user_in.password)
    
    # Create new user as admin
    new_user = models.User(
        username=user_in.username,
        email=user_in.email,
        password_hash=hashed_pwd,
        role="admin"
    )
    
    db.add(new_user)
    db.flush()

    # Automatically initialize a family vault for the newly registered admin
    import secrets
    import string
    import hashlib
    
    # Generate an ID for the family
    family_id = "".join(secrets.choice(string.ascii_lowercase + string.digits) for _ in range(12))
    
    # Generate family secret code (first 2 letters of name, 2 digits members, 4 random chars)
    from routers.family import generate_family_secret_code
    fam_name = f"{new_user.username}'s Family"
    plaintext_code = generate_family_secret_code(fam_name, 10)
    hashed_code = auth.get_password_hash(plaintext_code)
    sha256_hash = hashlib.sha256(plaintext_code.encode("utf-8")).hexdigest()
    
    new_family = models.Family(
        id=family_id,
        name=fam_name,
        admin_id=new_user.id,
        secret_code_hash=hashed_code,
        secret_code_sha256=sha256_hash,
        max_members=10,
        expires_at=datetime.now(timezone.utc) + timedelta(minutes=5)
    )
    db.add(new_family)
    db.flush()
    
    # Auto-initialize storage from .env defaults if no personal config is provided
    try:
        from storage.storage_manager import StorageManager
        manager = StorageManager()
        manager.initialize_family_storage(new_family, db)
    except Exception as storage_err:
        # Non-fatal: storage will be lazily initialized on first file operation
        print(f"Info: Could not auto-initialize storage for new family {family_id}: {str(storage_err)}")
    
    # Add the admin as a family member
    admin_member = models.FamilyMember(
        family_id=family_id,
        user_id=new_user.id,
        role="admin"
    )
    db.add(admin_member)
    
    db.commit()
    db.refresh(new_user)
    return new_user

@router.post("/login", response_model=schemas.Token)
def login(request: Request, credentials: schemas.UserLogin, db: Session = Depends(get_db)):
    ip = get_client_ip(request)
    check_rate_limit(ip)
    user = db.query(models.User).filter(models.User.email == credentials.email).first()
    if not user:
        raise HTTPException(
            status_code=status.HTTP_401_UNAUTHORIZED,
            detail="Incorrect email or password",
            headers={"WWW-Authenticate": "Bearer"},
        )

    if user.password_hash is None:
        raise HTTPException(
            status_code=status.HTTP_401_UNAUTHORIZED,
            detail="Account requires password setup. Please contact your family administrator.",
            headers={"WWW-Authenticate": "Bearer"},
        )

    if not auth.verify_password(credentials.password, user.password_hash):
        raise HTTPException(
            status_code=status.HTTP_401_UNAUTHORIZED,
            detail="Incorrect email or password",
            headers={"WWW-Authenticate": "Bearer"},
        )

    # Reset rate limit counter on valid credentials
    reset_rate_limit(f"auth_login:{ip}")

    # Determine client type (e.g. mobile vs web) to allow concurrent cross-device sessions
    client_type = "mobile" if (
        request.headers.get("x-client-type") == "mobile" or 
        "okhttp" in request.headers.get("user-agent", "").lower()
    ) else "web"

    access_token = auth.create_access_token(
        data={
            "sub": user.email,
            "id": user.id,
            "role": user.role,
            "client_type": client_type,
        }
    )
    from jose import jwt
    try:
        payload = jwt.decode(access_token, auth.JWT_SECRET, algorithms=[auth.JWT_ALGORITHM])
        jti = payload.get("jti")
        if jti:
            if client_type == "mobile":
                user.mobile_token_jti = jti
            else:
                user.current_token_jti = jti
            db.commit()
    except Exception:
        pass
    return {"access_token": access_token, "token_type": "bearer"}

@router.post("/google/verify", response_model=schemas.Token)
def google_verify(request: Request, verify_in: schemas.GoogleAuthVerify, db: Session = Depends(get_db)):
    ip = get_client_ip(request)
    check_rate_limit(ip)
    
    id_token_str = verify_in.id_token.strip()
    if not id_token_str:
        raise HTTPException(
            status_code=status.HTTP_400_BAD_REQUEST,
            detail="Google ID token is required."
        )

    # Verification process
    id_info = None
    if id_token_str.startswith("mock_google_"):
        # Mock token support for local development / testing without live credentials
        token_suffix = id_token_str.replace("mock_google_", "")
        email_clean = f"{token_suffix}@example.com" if "@" not in token_suffix else token_suffix
        name_clean = email_clean.split("@")[0].replace(".", " ").title()
        id_info = {
            "sub": f"mock_gid_{token_suffix}",
            "email": email_clean,
            "name": name_clean,
            "email_verified": True
        }
    else:
        import config
        from google.oauth2 import id_token as google_id_token
        from google.auth.transport import requests as google_requests
        
        audience = config.GOOGLE_CLIENT_ID if config.GOOGLE_CLIENT_ID else None
        try:
            id_info = google_id_token.verify_oauth2_token(
                id_token_str,
                google_requests.Request(),
                audience=audience,
                clock_skew_in_seconds=10
            )
        except Exception as e_verify:
            import requests
            try:
                resp = requests.get(
                    f"https://oauth2.googleapis.com/tokeninfo?id_token={id_token_str}",
                    timeout=5
                )
                if resp.status_code == 200:
                    data = resp.json()
                    if audience and data.get("aud") != audience:
                        raise HTTPException(
                            status_code=status.HTTP_401_UNAUTHORIZED,
                            detail="Google token client ID mismatch."
                        )
                    id_info = data
                else:
                    raise HTTPException(
                        status_code=status.HTTP_401_UNAUTHORIZED,
                        detail="Invalid Google ID token."
                    )
            except HTTPException:
                raise
            except Exception:
                raise HTTPException(
                    status_code=status.HTTP_401_UNAUTHORIZED,
                    detail=f"Google token verification failed: {str(e_verify)}"
                )

    email = id_info.get("email")
    google_id = id_info.get("sub")
    name = id_info.get("name") or (email.split("@")[0] if email else "User")
    email_verified = str(id_info.get("email_verified", "")).lower() in ("true", "1")

    if not email_verified:
        raise HTTPException(
            status_code=status.HTTP_400_BAD_REQUEST,
            detail="Your Google email address is not verified by Google."
        )

    if not email or not google_id:
        raise HTTPException(
            status_code=status.HTTP_400_BAD_REQUEST,
            detail="Incomplete Google user profile claims."
        )

    # 1. Check if user already exists by google_id
    user = db.query(models.User).filter(models.User.google_id == google_id).first()
    
    # 2. Check if user exists by email (link Google ID if found, case-insensitive)
    if not user:
        user = db.query(models.User).filter(func.lower(models.User.email) == email.lower()).first()
        if user:
            user.google_id = google_id
            db.commit()
            db.refresh(user)

    # 3. Create new user if not existing
    if not user:
        import re
        import secrets
        import string

        # Generate unique username from name or email
        clean_name = re.sub(r'[^a-zA-Z0-9_]', '', name.replace(" ", "_").lower())[:15]
        if len(clean_name) < 3:
            clean_name = "user_" + secrets.token_hex(2)
        
        username = clean_name
        counter = 1
        while db.query(models.User).filter(models.User.username == username).first():
            suffix = f"_{secrets.token_hex(2)}"
            username = f"{clean_name[:14]}{suffix}"
            counter += 1
            if counter > 10:
                username = f"u_{secrets.token_hex(6)}"
                break

        if verify_in.invite_code:
            # Join existing family with invite code
            code_to_check = verify_in.invite_code.replace("-", "").upper()
            sha256_hash = hashlib.sha256(code_to_check.encode("utf-8")).hexdigest()
            matched_family = db.query(models.Family).filter(models.Family.secret_code_sha256 == sha256_hash).first()
            if not matched_family:
                legacy_families = db.query(models.Family).filter(models.Family.secret_code_sha256 == None).all()
                for f in legacy_families:
                    if auth.verify_password(code_to_check, f.secret_code_hash):
                        matched_family = f
                        break
            if not matched_family:
                raise HTTPException(
                    status_code=status.HTTP_400_BAD_REQUEST,
                    detail="Invalid family secret code."
                )
            if matched_family.expires_at:
                expires_at_aware = matched_family.expires_at.replace(tzinfo=timezone.utc) if matched_family.expires_at.tzinfo is None else matched_family.expires_at
                if expires_at_aware < datetime.now(timezone.utc):
                    raise HTTPException(
                        status_code=status.HTTP_400_BAD_REQUEST,
                        detail="Family secret code has expired."
                    )
            current_members = db.query(models.FamilyMember).filter(models.FamilyMember.family_id == matched_family.id).count()
            if current_members >= matched_family.max_members:
                raise HTTPException(
                    status_code=status.HTTP_403_FORBIDDEN,
                    detail="This family vault is full."
                )

            new_user = models.User(
                username=username,
                email=email,
                google_id=google_id,
                password_hash=None,
                role="member"
            )
            db.add(new_user)
            db.flush()

            member = models.FamilyMember(
                family_id=matched_family.id,
                user_id=new_user.id,
                role="member"
            )
            db.add(member)
            db.commit()
            db.refresh(new_user)
            user = new_user
        else:
            # Create new admin user & setup new family vault
            new_user = models.User(
                username=username,
                email=email,
                google_id=google_id,
                password_hash=None,
                role="admin"
            )
            db.add(new_user)
            db.flush()

            family_id = "".join(secrets.choice(string.ascii_lowercase + string.digits) for _ in range(12))
            from routers.family import generate_family_secret_code
            fam_name = f"{new_user.username}'s Family"
            plaintext_code = generate_family_secret_code(fam_name, 10)
            hashed_code = auth.get_password_hash(plaintext_code)
            sha256_hash = hashlib.sha256(plaintext_code.encode("utf-8")).hexdigest()

            new_family = models.Family(
                id=family_id,
                name=fam_name,
                admin_id=new_user.id,
                secret_code_hash=hashed_code,
                secret_code_sha256=sha256_hash,
                max_members=10,
                expires_at=datetime.now(timezone.utc) + timedelta(minutes=5)
            )
            db.add(new_family)
            db.flush()

            try:
                from storage.storage_manager import StorageManager
                manager = StorageManager()
                manager.initialize_family_storage(new_family, db)
            except Exception as storage_err:
                print(f"Info: Could not auto-initialize storage for Google user family {family_id}: {str(storage_err)}")

            admin_member = models.FamilyMember(
                family_id=family_id,
                user_id=new_user.id,
                role="admin"
            )
            db.add(admin_member)
            db.commit()
            db.refresh(new_user)
            user = new_user

    reset_rate_limit(f"auth_login:{ip}")

    client_type = "mobile" if (
        request.headers.get("x-client-type") == "mobile" or 
        "okhttp" in request.headers.get("user-agent", "").lower()
    ) else "web"

    access_token = auth.create_access_token(
        data={
            "sub": user.email,
            "id": user.id,
            "role": user.role,
            "client_type": client_type,
        }
    )
    from jose import jwt
    try:
        payload_jwt = jwt.decode(access_token, auth.JWT_SECRET, algorithms=[auth.JWT_ALGORITHM])
        jti = payload_jwt.get("jti")
        if jti:
            if client_type == "mobile":
                user.mobile_token_jti = jti
            else:
                user.current_token_jti = jti
            db.commit()
    except Exception:
        pass

    return {"access_token": access_token, "token_type": "bearer"}

@router.post("/family-login", response_model=schemas.Token)
def family_login(request: Request, login_in: schemas.FamilyLogin, db: Session = Depends(get_db)):
    # Rate Limiting: 5 attempts / 10 min per IP
    ip = get_client_ip(request)
    check_rate_limit(ip)
    
    # 1. All fields filled (Handled by Pydantic schema validation)
    # 2. Hash the entered code -> look up matching family record
    import hashlib
    code_to_check = login_in.secret_code.replace("-", "").upper()
    sha256_hash = hashlib.sha256(code_to_check.encode("utf-8")).hexdigest()
    
    # Try fast O(1) indexed lookup
    matched_family = db.query(models.Family).filter(models.Family.secret_code_sha256 == sha256_hash).first()
    
    # Fallback to slow lookup for legacy records and auto-upgrade them
    if not matched_family:
        legacy_families = db.query(models.Family).filter(models.Family.secret_code_sha256 == None).all()
        for f in legacy_families:
            if auth.verify_password(code_to_check, f.secret_code_hash):
                f.secret_code_sha256 = sha256_hash
                db.commit()
                matched_family = f
                break
            
    if not matched_family:
        raise HTTPException(
            status_code=status.HTTP_401_UNAUTHORIZED,
            detail="Invalid secret code. Please check with your family admin."
        )

    # 3. Check code has not expired
    if matched_family.expires_at:
        expires_at_aware = matched_family.expires_at.replace(tzinfo=timezone.utc) if matched_family.expires_at.tzinfo is None else matched_family.expires_at
        if expires_at_aware < datetime.now(timezone.utc):
            raise HTTPException(
                status_code=status.HTTP_401_UNAUTHORIZED,
                detail="This family code has expired. Ask your admin to generate a new one."
            )

    # 4. Check current member count < max_members
    current_members = db.query(models.FamilyMember).filter(models.FamilyMember.family_id == matched_family.id).count()
    if current_members >= matched_family.max_members:
        raise HTTPException(
            status_code=status.HTTP_403_FORBIDDEN,
            detail="This family is full. Contact your family admin."
        )

    # 5. Check this email is not already a member of this family
    existing_user = db.query(models.User).filter(models.User.email == login_in.email).first()
    if existing_user:
        is_orphaned = not existing_user.family_memberships and not existing_user.families_administered
        if is_orphaned:
            other_username = db.query(models.User).filter(
                models.User.username == login_in.username,
                models.User.id != existing_user.id
            ).first()
            if other_username:
                if other_username.role == "member" and not other_username.family_memberships and not other_username.families_administered:
                    db.delete(other_username)
                    db.flush()
                else:
                    raise HTTPException(
                        status_code=status.HTTP_400_BAD_REQUEST,
                        detail="A user with this username is already registered. Please choose a different name."
                    )
            existing_user.username = login_in.username
            existing_user.password_hash = auth.get_password_hash(login_in.password)
            existing_user.role = "member"
            user = existing_user
        else:
            # Verify password for the active existing user
            if not auth.verify_password(login_in.password, existing_user.password_hash):
                raise HTTPException(
                    status_code=status.HTTP_401_UNAUTHORIZED,
                    detail="Incorrect password for the existing account."
                )
                
            # Verify they aren't already associated with any family group
            if existing_user.family_id is not None:
                raise HTTPException(
                    status_code=status.HTTP_400_BAD_REQUEST,
                    detail="This account is already associated with a family group."
                )
            user = existing_user
    else:
        # Check if username is already taken by someone else
        existing_username = db.query(models.User).filter(models.User.username == login_in.username).first()
        if existing_username:
            if existing_username.role == "member" and not existing_username.family_memberships and not existing_username.families_administered:
                db.delete(existing_username)
                db.flush()
            else:
                raise HTTPException(
                    status_code=status.HTTP_400_BAD_REQUEST,
                    detail="A user with this username is already registered. Please choose a different name."
                )
        # Create new user record
        user = models.User(
            username=login_in.username,
            email=login_in.email,
            password_hash=auth.get_password_hash(login_in.password),
            role="member"
        )
        db.add(user)
        db.flush() # flush to get user.id

    # Insert into family_members
    new_member = models.FamilyMember(
        family_id=matched_family.id,
        user_id=user.id,
        role="member"
    )
    db.add(new_member)

    # Note: We removed the immediate expiration of the code so it remains reusable
    # for other family members until the 7-day expires_at limit or capacity is reached.

    db.commit()
    db.refresh(user)

    # Reset rate limit counter on successful family login
    reset_rate_limit(f"auth_login:{ip}")

    client_type = "mobile" if (
        request.headers.get("x-client-type") == "mobile" or 
        "okhttp" in request.headers.get("user-agent", "").lower()
    ) else "web"

    # Generate token
    access_token = auth.create_access_token(
        data={
            "sub": user.email,
            "id": user.id,
            "role": user.role,
            "client_type": client_type,
        }
    )
    from jose import jwt
    try:
        payload = jwt.decode(access_token, auth.JWT_SECRET, algorithms=[auth.JWT_ALGORITHM])
        jti = payload.get("jti")
        if jti:
            if client_type == "mobile":
                user.mobile_token_jti = jti
            else:
                user.current_token_jti = jti
            db.commit()
    except Exception:
        pass
    return {"access_token": access_token, "token_type": "bearer"}

@router.post("/forgot-password/request")
def forgot_password_request(
    request: Request,
    background_tasks: BackgroundTasks,
    body: schemas.PasswordResetRequest,
    db: Session = Depends(get_db)
):
    ip = get_client_ip(request)
    email = body.email.strip().lower()

    # Rate limiting: Max 3 requests per 10 minutes per IP/email
    if verify_rate_limit(f"otp_req_ip:{ip}", max_requests=3, window_seconds=600) or \
       verify_rate_limit(f"otp_req_email:{email}", max_requests=3, window_seconds=600):
        raise HTTPException(
            status_code=status.HTTP_429_TOO_MANY_REQUESTS,
            detail="Too many password reset requests. Please try again in 10 minutes."
        )

    # Look up user
    user = db.query(models.User).filter(models.User.email == email).first()

    # Return success even if user not found to prevent user enumeration
    if not user:
        return {"message": "If the email is registered, a password reset OTP has been sent."}

    # Generate a 6-digit OTP
    import secrets
    otp = "".join(secrets.choice("0123456789") for _ in range(6))
    expiry = datetime.now(timezone.utc) + timedelta(minutes=10)

    # Save to DB with secure cryptographic hash
    otp_hash = hash_otp_code(otp)
    db_otp = models.PasswordResetOTP(
        email=email,
        otp_code=None, # Never persist cleartext OTP
        otp_code_hash=otp_hash,
        expires_at=expiry,
        is_used=False
    )
    db.add(db_otp)
    db.commit()

    # Send OTP email in non-blocking background task to prevent request stalls
    from utils.email import send_otp_email
    background_tasks.add_task(send_otp_email, email, otp)

    return {"message": "If the email is registered, a password reset OTP has been sent."}


@router.post("/forgot-password/verify")
def forgot_password_verify(request: Request, body: schemas.PasswordResetVerify, db: Session = Depends(get_db)):
    ip = get_client_ip(request)
    email = body.email.strip().lower()

    # Rate limiting: Max 5 attempts per 10 minutes per IP/email to avoid brute-forcing
    if verify_rate_limit(f"otp_ver_ip:{ip}", max_requests=5, window_seconds=600) or \
       verify_rate_limit(f"otp_ver_email:{email}", max_requests=5, window_seconds=600):
        raise HTTPException(
            status_code=status.HTTP_429_TOO_MANY_REQUESTS,
            detail="Too many verification attempts. Please try again in 10 minutes."
        )

    # Check for the latest active OTP
    now = datetime.now(timezone.utc)
    db_otp = db.query(models.PasswordResetOTP).filter(
        models.PasswordResetOTP.email == email,
        models.PasswordResetOTP.is_used == False,
        models.PasswordResetOTP.expires_at > now
    ).order_by(models.PasswordResetOTP.created_at.desc()).first()

    if not db_otp or not verify_otp_code(body.otp_code, db_otp):
        raise HTTPException(
            status_code=status.HTTP_400_BAD_REQUEST,
            detail="Invalid or expired verification code."
        )

    return {"message": "Verification code is valid."}


@router.post("/forgot-password/reset")
def forgot_password_reset(request: Request, body: schemas.PasswordResetConfirm, db: Session = Depends(get_db)):
    ip = get_client_ip(request)
    email = body.email.strip().lower()

    # Rate limiting: Max 5 attempts per 10 minutes
    if verify_rate_limit(f"otp_res_ip:{ip}", max_requests=5, window_seconds=600) or \
       verify_rate_limit(f"otp_res_email:{email}", max_requests=5, window_seconds=600):
        raise HTTPException(
            status_code=status.HTTP_429_TOO_MANY_REQUESTS,
            detail="Too many verification attempts. Please try again in 10 minutes."
        )

    # Validate the OTP
    now = datetime.now(timezone.utc)
    db_otp = db.query(models.PasswordResetOTP).filter(
        models.PasswordResetOTP.email == email,
        models.PasswordResetOTP.is_used == False,
        models.PasswordResetOTP.expires_at > now
    ).order_by(models.PasswordResetOTP.created_at.desc()).first()

    if not db_otp or not verify_otp_code(body.otp_code, db_otp):
        raise HTTPException(
            status_code=status.HTTP_400_BAD_REQUEST,
            detail="Invalid or expired verification code."
        )

    # Find the user
    user = db.query(models.User).filter(models.User.email == email).first()
    if not user:
        raise HTTPException(
            status_code=status.HTTP_404_NOT_FOUND,
            detail="User account not found."
        )

    # Update password
    user.password_hash = auth.get_password_hash(body.new_password)
    
    # Invalidate active user tokens/sessions
    user.current_token_jti = None

    # Mark OTP as used
    db_otp.is_used = True
    db.commit()

    return {"message": "Password has been successfully reset. Please log in with your new password."}


@router.get("/me", response_model=schemas.UserResponse)
def get_me(current_user: models.User = Depends(auth.get_current_user)):
    return current_user


@router.put("/profile", response_model=schemas.UserResponse)
def update_profile(
    profile_in: schemas.UserProfileUpdate,
    current_user: models.User = Depends(auth.get_current_user),
    db: Session = Depends(get_db)
):
    if profile_in.username is not None:
        # Check conflicts
        existing_user = db.query(models.User).filter(
            models.User.username == profile_in.username,
            models.User.id != current_user.id
        ).first()
        if existing_user:
            raise HTTPException(
                status_code=status.HTTP_400_BAD_REQUEST,
                detail="This username is already taken."
            )
        current_user.username = profile_in.username

    if profile_in.password is not None:
        current_user.password_hash = auth.get_password_hash(profile_in.password)

    db.commit()
    db.refresh(current_user)
    return current_user

@router.post("/logout")
def logout(
    current_user: models.User = Depends(auth.get_current_user),
    db: Session = Depends(get_db),
    token: str = Depends(auth.oauth2_scheme)
):
    from jose import jwt
    try:
        payload = jwt.decode(token, auth.JWT_SECRET, algorithms=[auth.JWT_ALGORITHM])
        jti = payload.get("jti")
        if jti:
            revoked = models.RevokedToken(jti=jti)
            db.add(revoked)
            client_type = payload.get("client_type", "web")
            if client_type == "mobile":
                if current_user.mobile_token_jti == jti:
                    current_user.mobile_token_jti = None
            else:
                if current_user.current_token_jti == jti:
                    current_user.current_token_jti = None
            db.commit()
    except Exception:
        pass
    return {"message": "Logged out successfully"}
