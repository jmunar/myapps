#[derive(sqlx::FromRow)]
pub struct Invite {
    pub token: String,
    pub expires_at: String,
    pub used_at: Option<String>,
    pub created_at: String,
}
