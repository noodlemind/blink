# GitHub Packages Authentication

GitHub Packages requires authentication even for installing public packages. Here's how to set it up:

## Option 1: Using Personal Access Token (Recommended)

### 1. Create a GitHub Personal Access Token

1. Go to https://github.com/settings/tokens/new
2. Give it a name (e.g., "npm-read-packages")
3. Select expiration (or "No expiration")
4. Select scope: **`read:packages`** (minimum required for installing)
5. Click "Generate token"
6. Copy the token (it starts with `ghp_`)

### 2. Configure npm Authentication

```bash
# Method A: Using npm login
npm login --scope=@noodlemind --registry=https://npm.pkg.github.com
# Username: YOUR_GITHUB_USERNAME
# Password: YOUR_PERSONAL_ACCESS_TOKEN (paste the ghp_ token)
# Email: your-email@example.com
```

OR

```bash
# Method B: Direct .npmrc configuration
echo "//npm.pkg.github.com/:_authToken=YOUR_PERSONAL_ACCESS_TOKEN" >> ~/.npmrc
echo "@noodlemind:registry=https://npm.pkg.github.com" >> ~/.npmrc
```

### 3. Install the Package

```bash
npm install -g @noodlemind/blink
```

## Option 2: Using GitHub CLI (If Installed)

If you have GitHub CLI installed and authenticated:

```bash
# Login to GitHub registry using gh
echo "//npm.pkg.github.com/:_authToken=$(gh auth token)" >> ~/.npmrc
echo "@noodlemind:registry=https://npm.pkg.github.com" >> ~/.npmrc

# Install
npm install -g @noodlemind/blink
```

## Option 3: Install from Release Assets (No Auth Required)

Download directly from GitHub Releases without authentication:

```bash
# Download the latest release
curl -L https://github.com/noodlemind/clype/releases/latest/download/clype-blink-0.1.1.tgz -o blink.tgz

# Install globally
npm install -g ./blink.tgz

# Clean up
rm blink.tgz
```

## Quick One-Liner (No Auth Required)

```bash
npm install -g https://github.com/noodlemind/clype/releases/latest/download/clype-blink-0.1.1.tgz
```

## Verify Installation

After installing, verify it works:

```bash
blink --version
blink --help
blink ++ "First note with blink!"
```

## Security Note

- Personal Access Tokens should be kept secure
- Use minimal scopes (read:packages only)
- Consider setting an expiration date
- Never commit tokens to repositories