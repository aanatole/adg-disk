class AdgDisk < Formula
  desc "Gestionnaire de stockage natif pour macOS : analyse, nettoyage, volumes APFS et santé SMART"
  homepage "https://github.com/aanatole/adg-disk"
  url "https://github.com/aanatole/adg-disk/archive/refs/tags/v0.5.0.tar.gz"
  license any_of: ["MIT", "Apache-2.0"]
  head "https://github.com/aanatole/adg-disk.git", branch: "main"

  depends_on "rust" => :build
  depends_on :macos
  depends_on "smartmontools" => :recommended

  def install
    system "cargo", "build", "--release", "--locked", "--workspace"
    bin.install "target/release/adg-disk"

    app = prefix/"adg-disk.app/Contents"
    (app/"MacOS").mkpath
    (app/"Resources").mkpath
    (app/"MacOS").install "target/release/adg-disk-gui"
    (app/"MacOS").install "target/release/adg-disk"
    app.install "packaging/macos/Info.plist"
    (app/"Resources").install "packaging/macos/adg-disk.svg"
  end

  def caveats
    <<~EOS
      Pour placer l'application graphique dans /Applications :
        ln -sf #{opt_prefix}/adg-disk.app /Applications/adg-disk.app

      Pour une visibilité complète de ~/Library et ~/.Trash, accordez
      l'« Accès complet au disque » à votre terminal et à adg-disk.app
      dans Réglages Système > Confidentialité et sécurité.
    EOS
  end

  test do
    assert_match "adg-disk", shell_output("#{bin}/adg-disk --version")
  end
end
