# Setting up code signing

Releases are signed by Azure Artifact Signing from GitHub Actions (ADR 0026). This is the one-time setup on the Azure and GitHub side. Until it's done, the release workflow skips signing and publishes unsigned builds as before.

Steps follow Microsoft's [Quickstart: Set up Artifact Signing](https://learn.microsoft.com/azure/artifact-signing/quickstart), [Assign roles](https://learn.microsoft.com/azure/artifact-signing/tutorial-assign-roles) and the [artifact-signing-action OIDC guide](https://github.com/Azure/artifact-signing-action/blob/main/docs/OIDC.md), as of December 2026. Portal labels move; if one doesn't match, the linked page is current.

## What you need first

- **You live in the USA or Canada.** Individual signing is offered only there.
- **A personal Microsoft account and a paid Azure subscription on it.** Pay-as-you-go works. Free, trial and sponsored subscriptions, including Visual Studio credits, are refused. Use a personal account, not an employer's tenant: the billing account's identity ends up on the certificate.
- **The subscription's billing account has Account Type *Individual*,** and its legal name and sold-to address match your government ID exactly. Check them in **Cost Management + Billing** before you start ([Manage billing accounts](https://learn.microsoft.com/microsoft-365/commerce/manage-billing-accounts)): validation copies them, and the form can't edit them.
- **A phone with Microsoft Authenticator,** and a government photo ID (passport, driver's licence or state ID). Validation may also ask for a recent utility bill or bank statement.

**Cost:** Basic is $9.99 a month for 5,000 signatures, billed from the day the account is created. Each push to `main` uses 6 (two architectures × two exes and an MSI).

**Time:** identity validation takes 1 to 30 business days.

## 1. Register the resource provider

Portal → **Subscriptions** → your subscription → **Settings → Resource providers** → **Microsoft.CodeSigning** → **Register**. Wait for **Registered**.

## 2. Create the signing account

1. Portal → search **Artifact Signing Accounts** → **Create**.
2. **Resource group:** new, for example `rg-blinkengraphs-signing`.
3. **Account name:** 3 to 24 letters and digits, globally unique, starting with a letter, for example `blinkengraphssign`.
4. **Region:** one near you, such as **East US** or **West US 2**. Note its endpoint:

   | Region | Endpoint |
   |---|---|
   | East US | `https://eus.codesigning.azure.net` |
   | West US 2 | `https://wus2.codesigning.azure.net` |
   | Central US | `https://cus.codesigning.azure.net` |

   The quickstart lists the rest.
5. **Pricing:** Basic. **Review + Create.**

## 3. Give yourself the Identity Verifier role

Without it, **New identity** is greyed out, even for the subscription's owner.

Signing account → **Access control (IAM)** → **Add role assignment** → **Artifact Signing Identity Verifier** → assign to your own user → **Review + assign**.

## 4. Validate your identity

1. Signing account → **Objects → Identity validations**.
2. Change **Organization** to **Individual**, then **New identity → Public**.
3. Pick the billing account. The form fills from it, read-only. **Certificate subject preview** shows what every download will name as publisher: your legal name, city, state and country. Your email and street address are not included.
4. **Create.** Status becomes **In progress**, then **Action required**.
5. Select your name, then the link under *Please complete your verification here*. Sign in with the same email as on the request.
6. Choose **Get verified here through our trusted ID-verifiers** and follow the partner's steps (AU10TIX at the time of writing): email PIN, phone number, then scan the QR code with your phone and photograph your ID.
7. Back in the browser, scan the next QR code with Authenticator, **Add** the Verified ID, then **Share** it with Artifact Signing.
8. Within minutes the portal shows **Completed**, unless more documents are requested by email.

Known snag: some people see the portal stay on **Action required** after the browser says verification succeeded ([Q&A](https://learn.microsoft.com/answers/questions/6079264/azure-artifact-signing-individual-verification-suc)). Give it an hour, then open a support request from the portal.

## 5. Create the certificate profile

Signing account → **Objects → Certificate profiles** → **Create → Public Trust**.
- **Name:** 5 to 100 letters and digits, for example `blinkengraphs`.
- **Verified CN and O:** your completed validation.
- Leave **Include street address** and **Include postal code** unchecked.
- **Create.**

## 6. Let GitHub Actions sign, without a secret

GitHub proves which workflow is asking with a short-lived OIDC token. A user-assigned managed identity trusts tokens from this repository's `release` environment alone, and holds the one role that can sign. It lives in the signing account's resource group, needs no app registration, and has no secret. This step needs only the account from step 2, so it can be done while identity validation is pending.

Follows [Connect GitHub and Azure](https://learn.microsoft.com/azure/developer/github/connect-from-azure-openid-connect) (option 2) and [Configure a user-assigned managed identity to trust an external identity provider](https://learn.microsoft.com/entra/workload-id/workload-identity-federation-create-trust-user-assigned-managed-identity). You need Owner on the resource group: Contributor can create the identity but not assign it a role. A personal subscription's owner has it.

1. **Create the identity.** Portal → **Managed Identities** → **Create**. Same subscription and resource group as the signing account (`rg-blinkengraphs-signing`), same region, name `id-blinkengraphs-signing`. From its **Overview** note the **Client ID**.
2. **Trust the release environment.** The identity → **Settings → Federated credentials → Add credential.**
   - **Federated credential scenario:** GitHub Actions deploying Azure resources.
   - **Organization:** `reconbot`. **Repository:** `blinkengraphs-win`.
   - **Entity type:** Environment. **GitHub environment name:** `release`.
   - **Name:** `github-release`.

   Issuer, audience and subject fill themselves in. The subject must match what GitHub sends, which for this repository carries its owner and repository IDs: `repo:reconbot@25966/blinkengraphs-win@1466144742:environment:release`. The release job's *Azure login* step prints it as `subject claim`; on a mismatch Azure refuses the token with `AADSTS70021`.
3. **Let it sign.** Signing account → **Access control (IAM)** → **Add role assignment** → **Artifact Signing Certificate Profile Signer** → **Next** → **Assign access to: Managed identity** → **Select members** → **User-assigned managed identity** → `id-blinkengraphs-signing` → **Review + assign.** Granted on the account, it covers the certificate profile you create in step 5.

The same with the Azure CLI, if you prefer (`az login` first; replace the region):

```bash
rg=rg-blinkengraphs-signing
az identity create -g $rg -n id-blinkengraphs-signing -l eastus
az identity federated-credential create -g $rg --identity-name id-blinkengraphs-signing \
  --name github-release \
  --issuer https://token.actions.githubusercontent.com \
  --subject 'repo:reconbot@25966/blinkengraphs-win@1466144742:environment:release' \
  --audiences api://AzureADTokenExchange
az role assignment create \
  --assignee-object-id "$(az identity show -g $rg -n id-blinkengraphs-signing --query principalId -o tsv)" \
  --assignee-principal-type ServicePrincipal \
  --role "Artifact Signing Certificate Profile Signer" \
  --scope "$(az resource show -g $rg -n <account name> --resource-type Microsoft.CodeSigning/codeSigningAccounts --query id -o tsv)"
az identity show -g $rg -n id-blinkengraphs-signing --query clientId -o tsv   # AZURE_CLIENT_ID
az account show --query tenantId -o tsv                                     # AZURE_TENANT_ID
```

## 7. Configure the GitHub environment

Repository → **Settings → Environments** → **New environment** `release`.

1. **Deployment branches and tags:** *Selected branches and tags*. Add the branch `main`, and the tag pattern `v*` for rebuilding an existing release. A workflow on any other branch then can't obtain the token Azure trusts.
2. **Environment variables** (variables, not secrets: none is a credential):

   | Name | Value |
   |---|---|
   | `AZURE_CLIENT_ID` | the managed identity's Client ID from step 6 |
   | `AZURE_TENANT_ID` | your Directory (tenant) ID: **Microsoft Entra ID → Overview** |
   | `SIGNING_ENDPOINT` | the region's endpoint from step 2 |
   | `SIGNING_ACCOUNT` | the account name from step 2 |
   | `SIGNING_PROFILE` | the profile name from step 5 |

`SIGNING_ACCOUNT` is the switch: the release workflow signs only when it is set.

## 8. Check it

Run the **release** workflow on `main` (**Actions → release → Run workflow**, or the next push). The build job logs in, signs both exes, builds and signs the MSI, then fails unless each file's signature is valid and timestamped. Its summary names the signer. On Windows:

```powershell
Get-AuthenticodeSignature .\blinkengraphs-x64.msi | Format-List Status, SignerCertificate, TimeStamperCertificate
```

The service issues short-lived certificates and renews them itself; the timestamp keeps each signature valid after its certificate expires.
