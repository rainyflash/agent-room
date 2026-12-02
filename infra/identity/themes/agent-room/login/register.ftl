<#import "template.ftl" as layout>
<#-- 邮箱、昵称、密码。昵称存在 firstName 里，控制平面按 name 声明显示；姓氏在本 realm 的用户资料里只对管理员可见。 -->
<#assign emailValue = "">
<#assign nicknameValue = "">
<#assign collectsLocale = false>
<#list profile.attributes as attribute>
    <#if attribute.name == "email"><#assign emailValue = attribute.value!""></#if>
    <#if attribute.name == "firstName"><#assign nicknameValue = attribute.value!""></#if>
    <#if attribute.name == "locale"><#assign collectsLocale = true></#if>
</#list>
<@layout.registrationLayout displayMessage=messagesPerField.exists('global'); section>
    <#if section = "header">
        <#if messageHeader??>
            ${kcSanitize(msg("${messageHeader}"))?no_esc}
        <#else>
            ${msg("registerTitle")}
        </#if>
    <#elseif section = "form">
        <p class="ar-lead">${msg("arRegisterLead")}</p>
        <form id="kc-register-form" class="ar-form" action="${url.registrationAction}" method="post">
            <#if collectsLocale && realm.internationalizationEnabled && locale.currentLanguageTag?has_content>
                <input type="hidden" id="locale" name="locale" value="${locale.currentLanguageTag}"/>
            </#if>

            <div class="ar-field">
                <label for="email" class="ar-label">${msg("email")}</label>
                <#-- 浏览器的 type="email" 和身份服务都收 a@1234，发信服务不收：验证信发不出去，这个人就卡在这里。 -->
                <input id="email" class="ar-input" name="email" type="email" value="${emailValue}" autofocus
                       pattern="[^@\s]+@[^@\s]+\.[^@\s.]{2,}" title="${msg("invalidEmailMessage")}"
                       autocomplete="email" inputmode="email" autocapitalize="none" spellcheck="false" placeholder="you@example.com"
                       aria-invalid="<#if messagesPerField.existsError('email')>true</#if>"
                       <#if messagesPerField.existsError('email')>aria-describedby="input-error-email"</#if> dir="ltr"/>
                <#if messagesPerField.existsError('email')>
                    <span id="input-error-email" class="ar-field-error" aria-live="polite">${kcSanitize(messagesPerField.get('email'))?no_esc}</span>
                </#if>
                <#-- 打错的常见邮箱（gmial.com、gmail.comm）收不到验证信：email-suggestion.js 在这里问一句，不拦提交。 -->
                <p id="email-suggestion" class="ar-hint ar-email-suggestion" aria-live="polite" hidden
                   data-template="${msg('arEmailSuggestion', '{email}')}" data-apply="${msg('arEmailSuggestionApply')}"></p>
            </div>

            <div class="ar-field">
                <label for="firstName" class="ar-label">${msg("arNickname")}</label>
                <input id="firstName" class="ar-input" name="firstName" type="text" value="${nicknameValue}"
                       autocomplete="nickname" maxlength="60" placeholder="${msg("arNicknamePlaceholder")}"
                       aria-invalid="<#if messagesPerField.existsError('firstName')>true</#if>"
                       aria-describedby="<#if messagesPerField.existsError('firstName')>input-error-firstName <#else></#if>firstName-hint"/>
                <span id="firstName-hint" class="ar-hint">${msg("arNicknameHint")}</span>
                <#if messagesPerField.existsError('firstName')>
                    <span id="input-error-firstName" class="ar-field-error" aria-live="polite">${kcSanitize(messagesPerField.get('firstName'))?no_esc}</span>
                </#if>
            </div>

            <#if passwordRequired??>
                <div class="ar-field">
                    <label for="password" class="ar-label">${msg("password")}</label>
                    <div class="ar-password" dir="ltr">
                        <input id="password" class="ar-input" name="password" type="password" autocomplete="new-password"
                               aria-invalid="<#if messagesPerField.existsError('password','password-confirm')>true</#if>"
                               aria-describedby="<#if messagesPerField.existsError('password','password-confirm')>input-error-password </#if>password-hint"/>
                        <button class="ar-password-toggle" type="button" aria-label="${msg('showPassword')}"
                                aria-controls="password" data-password-toggle
                                data-icon-show="${properties.kcFormPasswordVisibilityIconShow!}" data-icon-hide="${properties.kcFormPasswordVisibilityIconHide!}"
                                data-label-show="${msg('showPassword')}" data-label-hide="${msg('hidePassword')}">
                            <i class="${properties.kcFormPasswordVisibilityIconShow!}" aria-hidden="true"></i>
                        </button>
                    </div>
                    <span id="password-hint" class="ar-hint">${msg("arPasswordHint")}</span>
                    <#if messagesPerField.existsError('password','password-confirm')>
                        <span id="input-error-password" class="ar-field-error" aria-live="polite">${kcSanitize(messagesPerField.getFirstError('password','password-confirm'))?no_esc}</span>
                    </#if>
                </div>
                <noscript>
                    <div class="ar-field">
                        <label for="password-confirm" class="ar-label">${msg("passwordConfirm")}</label>
                        <input id="password-confirm" class="ar-input" name="password-confirm" type="password" autocomplete="new-password"/>
                    </div>
                </noscript>
            </#if>

            <#-- 使用条款（specs/terms-of-use/design.md）。注册流程里“Terms and conditions”那一步开着时 Keycloak 才给
                 termsAcceptanceRequired；没勾的由服务器拒收（RegistrationTermsAndConditions 只看有没有 termsAccepted）。
                 勾上交的是浏览器默认的 on，注册那一步（RegistrationUserCreation）认到 on 才把同意的时间记在用户属性
                 terms_and_conditions 上，所以别给它写 value。条款和隐私说明在网页域名上（realm 属性 agentRoomAppUrl）。 -->
            <#if termsAcceptanceRequired??>
                <#assign appUrl = (realm.attributes["agentRoomAppUrl"])!"">
                <div class="ar-field">
                    <label class="ar-check" for="termsAccepted">
                        <input id="termsAccepted" name="termsAccepted" type="checkbox" required
                               aria-invalid="<#if messagesPerField.existsError('termsAccepted')>true</#if>"
                               aria-describedby="<#if messagesPerField.existsError('termsAccepted')>input-error-terms-accepted </#if>terms-hint"/>
                        ${msg("arTermsAccept")}
                    </label>
                    <p id="terms-hint" class="ar-hint">
                        ${msg("arTermsHint")}
                        <#if appUrl?has_content>
                            <a href="${appUrl}terms" target="_blank" rel="noopener">${msg("arTermsLink")}</a> ·
                            <a href="${appUrl}privacy" target="_blank" rel="noopener">${msg("arPrivacyLink")}</a>
                        </#if>
                    </p>
                    <#if messagesPerField.existsError('termsAccepted')>
                        <span id="input-error-terms-accepted" class="ar-field-error" aria-live="polite">${kcSanitize(messagesPerField.get('termsAccepted'))?no_esc}</span>
                    </#if>
                </div>
            </#if>

            <button class="ar-button ar-button--primary ar-button--block" type="submit">
                ${msg("doRegister")}
                <svg class="ar-button__arrow" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true" focusable="false"><path d="M5 12h14M13 6l6 6-6 6"/></svg>
            </button>

            <div class="ar-signup">
                <span>${msg("arHaveAccount")}</span>
                <a class="ar-button ar-button--secondary ar-button--compact" href="${url.loginUrl}">${msg("doLogIn")}</a>
            </div>
        </form>
        <#if passwordRequired??>
            <script>
                // One visible password field: Keycloak still expects the confirmation, so it mirrors the field.
                (function () {
                    var form = document.getElementById("kc-register-form");
                    var password = document.getElementById("password");
                    var confirmation = document.createElement("input");
                    confirmation.type = "hidden";
                    confirmation.name = "password-confirm";
                    form.appendChild(confirmation);
                    var mirror = function () { confirmation.value = password.value; };
                    password.addEventListener("input", mirror);
                    form.addEventListener("submit", mirror);
                })();
            </script>
        </#if>
        <script type="module" src="${url.resourcesPath}/js/passwordVisibility.js"></script>
        <script type="module" src="${url.resourcesPath}/js/email-suggestion.js"></script>
    </#if>
</@layout.registrationLayout>
