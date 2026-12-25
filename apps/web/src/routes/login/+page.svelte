<script lang="ts">
  import { page } from '$app/state';
  import { goto } from '$app/navigation';
  import { resolve } from '$app/paths';
  import { DEFAULT_NAME, fetchBrandName } from '../../lib/config/brand';
  import { login, bootstrapAdmin, completeSecondFactor, loginWithPasskey, type MfaChallenge } from '../../lib/auth/session';
  import { getAssertion, passkeysSupported } from '../../lib/auth/webauthn';
  import { type DeviceAccount, accountInitial, loadAccounts, markAccountChosen, switchAccount } from '../../lib/auth/accounts';
  import Icon from '../../lib/ui/Icon.svelte';
  import QuickConnect from '../../lib/auth/QuickConnect.svelte';
  import { t } from '../../lib/i18n';
  import { isSafeHttpUrl } from '../../lib/safe-url';

  let name = $state(DEFAULT_NAME);
  let identifier = $state('');
  let password = $state('');
  let passwordShown = $state(false);
  let ssoEnabled = $state(false);
  let ssoProvider = $state('SSO');
  let ssoButtonLabel = $state('Se connecter avec SSO');
  let localLoginEnabled = $state(true);
  let needsBootstrap = $state(false);
  let busy = $state(false);
  let error = $state('');
  let mfa = $state<MfaChallenge | null>(null);
  let mfaCode = $state('');
  let useRecovery = $state(false);
  let canUsePasskeys = $state(false);
  let deviceAccounts = $state<DeviceAccount[]>([]);

  // Bootstrap form fields
  let bootstrapLogin = $state('admin');
  let bootstrapPassword = $state('');
  let bootstrapConfirm = $state('');
  let bootstrapToken = $state('');
  let httpBootstrapEnabled = $state(true);

  function mapError(code: string): string {
    switch (code) {
      case 'local_login_disabled':
        return $t('local_sign_in_is_disabled_please');
      case 'local_administrator_required':
        return $t('a_local_fallback_administrator_account_must');
      case 'oidc_invalid_response':
        return $t('the_sso_provider_s_response_is');
      case 'oidc_group_denied':
        return $t('access_denied_your_sso_account_does');
      case 'oidc_account_disabled':
        return $t('your_user_account_has_been_disabled');
      case 'oidc_provider_unavailable':
        return $t('the_sso_identity_provider_is_unavailable');
      case 'oidc_disabled':
        return $t('sso_openid_connect_authentication_is_not');
      case 'oidc_identity_already_linked':
        return $t('this_sso_identity_is_already_linked');
      case 'link_session_expired':
        return $t('the_temporary_account_linking_session_has');
      case 'try_later':
        return $t('too_many_recent_attempts_please_wait');
      case 'session_expired':
        return $t('your_session_has_expired_please_sign');
      case 'authentication_required':
        return $t('authentication_required_to_access_your');
      case 'bootstrap_closed':
        return $t('server_initialisation_is_already_closed');
      case 'invalid_bootstrap_token':
        return $t('invalid_initialisation_code_check_the_server');
      case 'http_bootstrap_disabled':
        return $t('web_initialisation_is_disabled_use_the');
      default:
        return code ? decodeURIComponent(code) : $t('an_error_occurred_during_authentication');
    }
  }

  async function sso() {
    if (busy) return;
    busy = true;
    error = '';
    // The desktop application signs in through the computer's own browser and
    // comes back by itself; the button is free again in case it is closed.
    const desktop = (window as { aetherDesktop?: { sso?: () => void } }).aetherDesktop;
    if (desktop?.sso) {
      desktop.sso();
      setTimeout(() => (busy = false), 4000);
      return;
    }
    try {
      const response = await fetch('/api/v1/auth/oidc/start', {
        method: 'POST',
        credentials: 'same-origin',
        headers: { 'Content-Type': 'application/json' },
        signal: AbortSignal.timeout(15000)
      });
      if (!response.ok) {
        const data = await response.json().catch(() => null);
        const code = data?.error;
        throw new Error(code ? mapError(code) : $t('sso_is_unavailable_try_again_or'));
      }
      const data: { url: string } = await response.json();
      if (!data.url || !isSafeHttpUrl(data.url)) throw new Error($t('invalid_sso_redirect_url'));
      window.location.assign(data.url);
    } catch (failure) {
      error = failure instanceof Error ? failure.message : $t('sso_sign_in_unavailable');
      busy = false;
    }
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    error = '';
    try {
      const challenge = await login(identifier, password);
      password = '';
      if (challenge) {
        mfa = challenge;
        mfaCode = '';
        useRecovery = false;
        return;
      }
      await signedIn();
    } catch (failure) {
      error = failure instanceof Error ? failure.message : $t('sign_in_is_unavailable_try_again');
    } finally {
      password = '';
      busy = false;
    }
  }

  async function signedIn() {
    await goto(resolve('/'), { replaceState: true });
  }

  // Accounts already signed in on this browser and set aside: one click to come back.
  async function resume(account: DeviceAccount) {
    if (busy) return;
    // Its PIN is typed on the accounts screen, keypad included.
    if (account.hasPin) { window.location.assign(resolve('accounts/')); return; }
    busy = true;
    error = '';
    try {
      await switchAccount('', account.id);
      window.location.assign(resolve('/'));
    } catch (failure) {
      error = failure instanceof Error ? failure.message : $t('accounts_unavailable');
      deviceAccounts = deviceAccounts.filter((known) => known.id !== account.id);
      busy = false;
    }
  }

  function passkeyError(failure: unknown): string {
    // The browser rejects with NotAllowedError when the user dismisses its dialog.
    if (failure instanceof DOMException) return $t('passkey_cancelled_or_unavailable');
    return failure instanceof Error ? failure.message : $t('sign_in_is_unavailable_try_again');
  }

  async function submitSecondFactor(event: SubmitEvent) {
    event.preventDefault();
    if (busy || !mfa) return;
    busy = true;
    error = '';
    try {
      await completeSecondFactor(mfa, useRecovery ? { recoveryCode: mfaCode } : { code: mfaCode.replace(/\s/g, '') });
      mfa = null;
      await signedIn();
    } catch (failure) {
      error = failure instanceof Error ? failure.message : $t('sign_in_is_unavailable_try_again');
      if (error === $t('mfa_step_expired_sign_in_again')) mfa = null;
    } finally {
      mfaCode = '';
      busy = false;
    }
  }

  async function secondFactorPasskey() {
    if (busy || !mfa?.passkey) return;
    busy = true;
    error = '';
    try {
      await completeSecondFactor(mfa, { passkey: await getAssertion(mfa.passkey) });
      mfa = null;
      await signedIn();
    } catch (failure) {
      error = passkeyError(failure);
    } finally {
      busy = false;
    }
  }

  async function signInWithPasskey() {
    if (busy) return;
    busy = true;
    error = '';
    try {
      await loginWithPasskey();
      await signedIn();
    } catch (failure) {
      error = passkeyError(failure);
    } finally {
      busy = false;
    }
  }

  async function submitBootstrap(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    if (!bootstrapToken.trim()) {
      error = $t('please_enter_the_initialisation_code_shown');
      return;
    }
    if (bootstrapPassword.length < 15) {
      error = $t('the_password_must_be_at_least');
      return;
    }
    if (bootstrapPassword !== bootstrapConfirm) {
      error = $t('the_password_confirmation_does_not_match');
      return;
    }
    busy = true;
    error = '';
    try {
      await bootstrapAdmin(bootstrapLogin.trim().toLowerCase(), bootstrapPassword, bootstrapToken.trim());
      bootstrapPassword = '';
      bootstrapConfirm = '';
      bootstrapToken = '';
      await goto(resolve('/'), { replaceState: true });
    } catch (failure) {
      error = failure instanceof Error ? failure.message : $t('initialisation_failed');
    } finally {
      bootstrapPassword = '';
      bootstrapConfirm = '';
      busy = false;
    }
  }

  $effect(() => {
    const controller = new AbortController();
    canUsePasskeys = passkeysSupported();

    // Check query params for redirected errors
    const errParam = page.url.searchParams.get('error');
    if (errParam) {
      error = mapError(errParam);
    }

    // Whoever signs in from this page has chosen the account: no launch picker afterwards.
    markAccountChosen();
    loadAccounts(controller.signal)
      .then((device) => { deviceAccounts = device.accounts.filter((account) => !account.current); })
      .catch(() => { deviceAccounts = []; });

    // Check bootstrap status (is this the first run?)
    fetch('/api/v1/auth/bootstrap/status', { signal: controller.signal })
      .then(r => r.ok ? r.json() : { needsBootstrap: false })
      .then(data => {
        needsBootstrap = data.needsBootstrap === true;
        if (needsBootstrap) {
          void goto(resolve('setup/'), { replaceState: true });
          return;
        }
        if (typeof data.localLoginEnabled === 'boolean') {
          localLoginEnabled = data.localLoginEnabled;
        }
        if (typeof data.httpBootstrapEnabled === 'boolean') {
          httpBootstrapEnabled = data.httpBootstrapEnabled;
        }
      })
      .catch(() => {});

    // Check OIDC status
    fetch('/api/v1/auth/oidc/status', { signal: controller.signal })
      .then(r => r.ok ? r.json() : { enabled: false })
      .then(data => {
        ssoEnabled = data.enabled === true;
        if (typeof data.buttonLabel === 'string' && data.buttonLabel.trim()) {
          ssoButtonLabel = data.buttonLabel;
        }
        if (data.provider && typeof data.provider === 'string') {
          ssoProvider = data.provider;
        }
        if (typeof data.localLoginEnabled === 'boolean') {
          localLoginEnabled = data.localLoginEnabled;
        }
      })
      .catch(() => {});

    fetchBrandName(controller.signal).then(brandName => {
      name = brandName;
    });

    return () => controller.abort();
  });
</script>

<svelte:head>
  <title>{needsBootstrap ? 'Initialisation' : 'Connexion'} · {name}</title>
  <meta name="description" content="Connectez-vous à votre médiathèque Aether." />
</svelte:head>

<main class="login-viewport">
  <div class="login-wrapper">
    <header class="brand-header">
      <div class="brand-badge">
        <svg class="brand-icon" viewBox="0 0 256 256" width="44" height="44" aria-hidden="true">
          <defs><linearGradient id="login-brand" x1="0" y1="0" x2="1" y2="1"><stop offset="0" class="logo-stop-a" /><stop offset="1" class="logo-stop-b" /></linearGradient></defs>
          <path d="M64 192 V48 L216 128 L116 180" fill="none" stroke="url(#login-brand)" stroke-width="30" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
        <span class="brand-title">{name}</span>
      </div>
      <p class="brand-tagline">{$t('your_cinema_at_home')}</p>
    </header>

    {#if needsBootstrap}
      <!-- Premier démarrage : création de l'administrateur initial -->
      <section class="login-card" aria-labelledby="setup-title">
        <div class="card-intro">
          <span class="badge-setup">{$t('first_start')}</span>
          <h1 id="setup-title">{$t('create_the_administrator')}</h1>
          <p class="card-desc">
            {$t('welcome_no_account_has_been_configured')}
          </p>
        </div>

        {#if error}
          <div class="error-banner" role="alert">
            <Icon name="alert" size={18} />
            <p class="error-text">{error}</p>
          </div>
        {/if}

        {#if !httpBootstrapEnabled}
          <div class="error-banner" role="alert">
            <Icon name="alert" size={18} />
            <p class="error-text">
              {$t('web_initialisation_is_disabled_please_run')} <code>media-bootstrap</code> {$t('in_a_terminal_to_create_the')}
            </p>
          </div>
        {:else}
        <form class="login-form" onsubmit={submitBootstrap} aria-busy={busy}>
          <div class="field-group">
            <label for="bootstrap-token" class="field-label">
              <span>{$t('initialisation_code_server_token')}</span>
            </label>
            <div class="input-container">
              <span class="input-icon" aria-hidden="true"><Icon name="key" size={17} /></span>
              <input
                id="bootstrap-token"
                name="bootstrap-token"
                type="password"
                autocomplete="off"
                spellcheck="false"
                required
                bind:value={bootstrapToken}
                disabled={busy}
                placeholder={$t('code_shown_in_the_server_console')}
              />
            </div>
            <span class="field-hint">{$t('check_the_server_logs_or_the')}</span>
          </div>

          <div class="field-group">
            <label for="bootstrap-login" class="field-label">
              <span>{$t('administrator_username')}</span>
            </label>
            <div class="input-container">
              <span class="input-icon" aria-hidden="true"><Icon name="profile" size={17} /></span>
              <input
                id="bootstrap-login"
                name="bootstrap-login"
                autocomplete="username"
                autocapitalize="none"
                spellcheck="false"
                maxlength="64"
                required
                bind:value={bootstrapLogin}
                disabled={busy}
                placeholder={$t('e_g_admin')}
              />
            </div>
            <span class="field-hint">{$t('lowercase_letters_digits_hyphens_and_dots')}</span>
          </div>

          <div class="field-group">
            <label for="bootstrap-password" class="field-label">
              <span>{$t('password_15_characters_min')}</span>
            </label>
            <div class="input-container">
              <span class="input-icon" aria-hidden="true"><Icon name="lock" size={17} /></span>
              <input
                id="bootstrap-password"
                name="bootstrap-password"
                type="password"
                autocomplete="new-password"
                minlength="15"
                maxlength="512"
                required
                bind:value={bootstrapPassword}
                disabled={busy}
                placeholder="••••••••••••••••"
              />
            </div>
            <span class="field-hint">{$t('core_security_requirement_at_least_15')}</span>
          </div>

          <div class="field-group">
            <label for="bootstrap-confirm" class="field-label">
              <span>{$t('confirm_the_password')}</span>
            </label>
            <div class="input-container">
              <span class="input-icon" aria-hidden="true"><Icon name="lock" size={17} /></span>
              <input
                id="bootstrap-confirm"
                name="bootstrap-confirm"
                type="password"
                autocomplete="new-password"
                minlength="15"
                maxlength="512"
                required
                bind:value={bootstrapConfirm}
                disabled={busy}
                placeholder="••••••••••••••••"
              />
            </div>
          </div>

          <button type="submit" class="btn-submit" disabled={busy}>
            <span class="btn-submit-text">{busy ? $t('initialising') : $t('initialise_the_server')}</span>
            <span class="arrow-glyph" aria-hidden="true">→</span>
          </button>
        </form>
        {/if}

        <footer class="card-footer">
          <p class="help-text">
            {$t('this_account_is_unique_and_permanent')}
          </p>
        </footer>
      </section>

    {:else}
      <!-- Connexion standard (SSO ou compte local) -->
      <section class="login-card" aria-labelledby="login-title">
        <div class="card-intro">
          <h1 id="login-title">{$t('welcome_home')}</h1>
          <p class="card-desc">{$t('sign_in_to_find_your_films')}</p>
        </div>

        {#if error}
          <div class="error-banner" role="alert">
            <Icon name="alert" size={18} />
            <p class="error-text">{error}</p>
          </div>
        {/if}

        {#if deviceAccounts.length && !mfa}
          <div class="known-accounts">
            <p class="known-title">{$t('accounts_continue_as')}</p>
            {#each deviceAccounts as account (account.id)}
              <button type="button" class="known-account" disabled={busy} onclick={() => resume(account)}>
                <span class="known-avatar" aria-hidden="true">{accountInitial(account.name)}</span>
                <span class="known-name">{account.name}</span>
                <Icon name="chevron" size={14} />
              </button>
            {/each}
          </div>
        {/if}

        {#if ssoEnabled}
          <div class="sso-section">
            <button
              type="button"
              class="btn-sso"
              onclick={sso}
              disabled={busy}
              aria-label={ssoButtonLabel}
            >
              <span class="btn-sso-left">
                <span class="sso-icon"><Icon name="shield" size={20} /></span>
                <span class="btn-sso-text">{ssoButtonLabel}</span>
              </span>
              <span class="btn-sso-right">
                {#if ssoProvider && ssoProvider !== 'SSO'}
                  <span class="provider-pill" aria-hidden="true">{ssoProvider}</span>
                {/if}
                <span class="arrow-glyph" aria-hidden="true">→</span>
              </span>
            </button>
          </div>

          {#if localLoginEnabled}
            <div class="divider" role="separator">
              <span class="divider-line"></span>
              <span class="divider-text">{$t('or_with_a_local_username')}</span>
              <span class="divider-line"></span>
            </div>
          {/if}
        {/if}

        {#if localLoginEnabled && mfa}
          <form class="login-form" onsubmit={submitSecondFactor} aria-busy={busy}>
            {#if mfa.methods.includes('totp')}
              <div class="field-group">
                <label for="mfa-code" class="field-label">
                  <span>{useRecovery ? $t('recovery_code') : $t('authenticator_app_code')}</span>
                </label>
                <div class="input-container">
                  <span class="input-icon" aria-hidden="true"><Icon name="shield" size={17} /></span>
                  {#if useRecovery}
                    <input id="mfa-code" name="recovery-code" autocomplete="off" autocapitalize="characters" spellcheck="false" maxlength="11" required bind:value={mfaCode} disabled={busy} />
                  {:else}
                    <input id="mfa-code" name="one-time-code" autocomplete="one-time-code" inputmode="numeric" maxlength="7" required bind:value={mfaCode} disabled={busy} />
                  {/if}
                </div>
                <span class="field-hint">{useRecovery ? $t('each_recovery_code_works_once') : $t('enter_the_6_digit_code_shown')}</span>
              </div>
              <button type="submit" class="btn-submit" disabled={busy}>
                <span class="btn-submit-text">{busy ? $t('signing_in') : $t('verify')}</span>
                <span class="arrow-glyph" aria-hidden="true">→</span>
              </button>
              <button type="button" class="btn-link" onclick={() => { useRecovery = !useRecovery; mfaCode = ''; }} disabled={busy}>
                {useRecovery ? $t('use_the_authenticator_app') : $t('use_a_recovery_code')}
              </button>
            {/if}
            {#if mfa.passkey && canUsePasskeys}
              <button type="button" class="btn-sso" onclick={secondFactorPasskey} disabled={busy}>
                <span class="btn-sso-left"><span class="sso-icon"><Icon name="shield" size={20} /></span><span class="btn-sso-text">{$t('confirm_with_a_passkey')}</span></span>
              </button>
            {/if}
            <button type="button" class="btn-link" onclick={() => { mfa = null; error = ''; }} disabled={busy}>{$t('back')}</button>
          </form>
        {:else if localLoginEnabled}
          <form class="login-form" onsubmit={submit} aria-busy={busy}>
            <div class="field-group">
              <label for="login" class="field-label">
                <span>{$t('auth_username')}</span>
              </label>
              <div class="input-container">
                <span class="input-icon" aria-hidden="true"><Icon name="profile" size={17} /></span>
                <input
                  id="login"
                  name="username"
                  autocomplete="username"
                  autocapitalize="none"
                  spellcheck="false"
                  maxlength="64"
                  required
                  bind:value={identifier}
                  disabled={busy}
                  placeholder={$t('e_g_username')}
                />
              </div>
            </div>

            <div class="field-group">
              <label for="password" class="field-label">
                <span>{$t('password')}</span>
              </label>
              <div class="input-container">
                <span class="input-icon" aria-hidden="true"><Icon name="lock" size={17} /></span>
                <input
                  id="password"
                  name="password"
                  type={passwordShown ? 'text' : 'password'}
                  autocomplete="current-password"
                  maxlength="512"
                  required
                  bind:value={password}
                  disabled={busy}
                  placeholder="••••••••••••"
                />
                <button type="button" class="reveal" aria-pressed={passwordShown} aria-label={$t('show_password')} title={$t('show_password')} onclick={() => (passwordShown = !passwordShown)}><Icon name={passwordShown ? 'eye-off' : 'eye'} size={18} /></button>
              </div>
            </div>

            <button type="submit" class="btn-submit" disabled={busy}>
              <span class="btn-submit-text">{busy ? $t('signing_in') : $t('sign_in')}</span>
              <span class="arrow-glyph" aria-hidden="true">→</span>
            </button>
            {#if canUsePasskeys}
              <button type="button" class="btn-sso centered" onclick={signInWithPasskey} disabled={busy}>
                <span class="btn-sso-left"><span class="sso-icon"><Icon name="key" size={20} /></span><span class="btn-sso-text">{$t('sign_in_with_a_passkey')}</span></span>
              </button>
            {/if}
          </form>
        {/if}

        <QuickConnect />

        {#if !localLoginEnabled || ssoEnabled}<footer class="card-footer">
          {#if !localLoginEnabled}
            <p class="help-text">
              {$t('local_sign_in_is_disabled_use', { ssoProvider })}
            </p>
          {:else}
            <p class="help-text">
              {$t('single_sign_on_sso_is_enabled')}
            </p>
          {/if}
        </footer>{/if}
      </section>
    {/if}

  </div>
</main>

<style>
  .login-viewport {
    min-height: 100svh;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 40px var(--gutter);
    background: var(--bg);
    color: var(--tx);
  }

  .login-wrapper {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: 24px;
    width: 100%;
    max-width: 440px;
    min-width: 0;
  }

  .brand-header {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    text-align: center;
  }

  .brand-badge {
    display: flex;
    align-items: center;
    gap: 12px;
    min-width: 0;
  }

  .brand-icon { flex: none; }

  .brand-title {
    min-width: 0;
    font-size: 28px;
    font-weight: 800;
    letter-spacing: -0.03em;
    color: var(--tx);
    overflow-wrap: anywhere;
  }

  .brand-tagline {
    margin: 0;
    font-size: 12px;
    font-weight: 700;
    letter-spacing: 0.07em;
    text-transform: uppercase;
    color: var(--mu);
  }

  .login-card {
    display: flex;
    flex-direction: column;
    gap: 20px;
    min-width: 0;
    padding: 32px;
    background: var(--bg-2);
    border: 1px solid var(--line);
    border-radius: var(--r-xl);
    overflow-wrap: anywhere;
  }

  .card-intro {
    display: flex;
    flex-direction: column;
    align-items: flex-start;
    gap: 8px;
  }

  .badge-setup {
    display: inline-flex;
    align-items: center;
    height: 24px;
    padding: 0 9px;
    border-radius: var(--r-xs);
    background: var(--ac-soft);
    color: var(--ac);
    font-size: 12px;
    font-weight: 700;
  }

  h1 {
    margin: 0;
    font-size: clamp(28px, 4vw, 34px);
    font-weight: 800;
    letter-spacing: -0.03em;
    line-height: 1.1;
    color: var(--tx);
  }

  .card-desc {
    margin: 0;
    font-size: 15px;
    line-height: 1.6;
    color: var(--mu);
  }

  .error-banner {
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 12px 14px;
    border-radius: var(--r-sm);
    background: var(--err-soft);
    color: var(--err);
  }

  .error-banner > :global(svg) { flex: none; margin-top: 2px; }
  .known-accounts { display: flex; flex-direction: column; gap: 8px; }
  .known-title { margin: 0; color: var(--mu); font-size: 13px; font-weight: 600; }
  .known-account { display: flex; align-items: center; gap: 12px; min-height: 48px; padding: 6px 14px 6px 6px; border: 1px solid var(--line); border-radius: var(--r-md); background: var(--pn); color: var(--tx); font: inherit; font-weight: 700; text-align: left; cursor: pointer; }
  .known-account:hover:not(:disabled) { background: var(--pn-2); }
  .known-account:focus-visible { outline: 2px solid var(--ac); outline-offset: 2px; }
  .known-account:disabled { opacity: .6; cursor: default; }
  .known-avatar { display: grid; place-items: center; flex: none; width: 36px; height: 36px; border-radius: var(--r-sm); background: var(--pn-2); font-weight: 800; }
  .known-name { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }

  .error-text {
    margin: 0;
    font-size: 14px;
    font-weight: 600;
    line-height: 1.5;
  }

  .error-text code {
    font-family: var(--font-mono);
    font-size: 13px;
  }

  .sso-section {
    display: flex;
    flex-direction: column;
  }

  .btn-sso {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
    min-height: 48px;
    padding: 0 16px;
    border: 0;
    border-radius: var(--r-md);
    background: var(--pn-2);
    color: var(--tx);
    font: inherit;
    font-size: 15px;
    font-weight: 700;
    text-align: left;
    cursor: pointer;
    transition: background-color var(--t-fast) ease, transform var(--t-fast) var(--ease);
  }

  .centered { justify-content: center; }

  .btn-sso:hover:not(:disabled) {
    background: var(--pn-3);
  }

  .btn-sso:active:not(:disabled),
  .btn-submit:active:not(:disabled) {
    transform: scale(0.98);
  }

  .btn-sso:disabled,
  .btn-submit:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .btn-sso-left {
    display: flex;
    align-items: center;
    gap: 10px;
    min-width: 0;
  }

  .sso-icon {
    display: grid;
    place-items: center;
    flex: none;
    color: var(--mu);
  }

  .btn-sso-right {
    display: flex;
    align-items: center;
    gap: 10px;
    flex: none;
  }

  .provider-pill {
    display: inline-flex;
    align-items: center;
    height: 24px;
    padding: 0 9px;
    border-radius: var(--r-xs);
    background: var(--pn-2);
    color: var(--mu);
    font-size: 12px;
    font-weight: 700;
  }

  .divider {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  .divider-line {
    flex: 1;
    height: 1px;
    background: var(--line);
  }

  .divider-text {
    flex: none;
    font-size: 13px;
    font-weight: 600;
    color: var(--mu);
  }

  .login-form {
    display: flex;
    flex-direction: column;
    gap: 16px;
  }

  .field-group {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .field-label {
    font-size: 14px;
    font-weight: 700;
    color: var(--tx);
  }

  .field-hint {
    font-size: 13px;
    line-height: 1.5;
    color: var(--mu);
  }

  .input-container {
    position: relative;
    display: flex;
    align-items: center;
  }

  .reveal { position: absolute; right: 5px; display: grid; place-items: center; width: 38px; height: 38px; min-height: 38px; padding: 0; border: 0; border-radius: var(--radius-sm); background: none; color: var(--mu); cursor: pointer; }
  .reveal:hover { background: var(--pn-2); color: var(--tx); }
  .reveal:focus-visible { outline: 2px solid var(--ac); }
  .input-container:has(.reveal) input { padding-right: 50px; }

  .input-icon {
    position: absolute;
    left: 14px;
    display: grid;
    place-items: center;
    color: var(--mu);
    pointer-events: none;
  }

  input {
    width: 100%;
    height: 46px;
    min-height: 46px;
    padding: 0 14px 0 42px;
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    background: var(--pn);
    color: var(--tx);
    font: inherit;
    font-size: 15px;
    font-weight: 500;
    box-shadow: none;
    transition: border-color var(--t-fast) ease, background-color var(--t-fast) ease;
  }

  input::placeholder {
    color: var(--mu-2);
  }

  input:hover:not(:disabled) {
    background: var(--pn-2);
  }

  input:focus {
    outline: none;
    border-color: var(--ac);
    background: var(--bg-3);
  }

  input:disabled {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .btn-submit {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 10px;
    width: 100%;
    height: 48px;
    margin-top: 4px;
    padding: 0 22px;
    border: 0;
    border-radius: var(--r-md);
    background: var(--btn);
    color: var(--btn-tx);
    font: inherit;
    font-size: 15px;
    font-weight: 700;
    cursor: pointer;
    transition: opacity var(--t-fast) ease, transform var(--t-fast) var(--ease);
  }

  .btn-submit:hover:not(:disabled) {
    opacity: 0.9;
  }

  .btn-sso:focus-visible,
  .btn-submit:focus-visible,
  input:focus-visible {
    outline: 2px solid var(--ac);
    outline-offset: 3px;
  }

  .arrow-glyph {
    display: inline-block;
    transition: transform var(--t-fast) var(--ease);
  }

  .btn-sso:hover:not(:disabled) .arrow-glyph,
  .btn-submit:hover:not(:disabled) .arrow-glyph {
    transform: translateX(3px);
  }

  .btn-link {
    align-self: center;
    padding: 6px 8px;
    border: 0;
    background: none;
    color: var(--mu);
    font: inherit;
    font-size: 14px;
    font-weight: 600;
    cursor: pointer;
  }

  .btn-link:hover:not(:disabled) { color: var(--tx); }
  .btn-link:focus-visible { outline: 2px solid var(--ac); outline-offset: 3px; }

  .card-footer {
    padding-top: 16px;
    border-top: 1px solid var(--line);
  }

  .help-text {
    margin: 0;
    font-size: 13px;
    line-height: 1.6;
    color: var(--mu);
  }

  @media (prefers-reduced-motion: reduce) {
    .btn-sso:hover:not(:disabled) .arrow-glyph,
    .btn-submit:hover:not(:disabled) .arrow-glyph { transform: none; }
  }

  @media (max-width: 480px) {
    .login-viewport {
      align-items: flex-start;
      padding-top: 32px;
      padding-bottom: 32px;
    }

    .login-card {
      padding: 20px;
      border-radius: var(--r-lg);
    }

    .brand-title { font-size: 24px; }
  }

  /* La CSP interdit les attributs style : couleurs du dégradé du logo ici. */
  .logo-stop-a { stop-color: var(--logo-a); }
  .logo-stop-b { stop-color: var(--logo-b); }
</style>
