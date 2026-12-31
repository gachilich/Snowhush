self: { config, lib, pkgs, ... }:
let
  cfg = config.programs.snowhush;
  settings = lib.mapAttrsToList (k: v: "${k}=${if v == true then "1" else if v == false then "0" else toString v}") cfg.settings;
in {
  options.programs.snowhush = {
    enable = lib.mkEnableOption "Snowhush";
    package = lib.mkOption {
      type = lib.types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
    };
    autostart = lib.mkEnableOption "Snowhush at graphical login";
    settings = lib.mkOption {
      type = lib.types.attrsOf (lib.types.either lib.types.bool lib.types.ints.unsigned);
      default = {};
      description = "Snowhush settings applied at startup. Boolean values are written as 1 or 0.";
    };
  };
  config = lib.mkIf cfg.enable {
    assertions = [ {
      assertion = builtins.all (n: builtins.isInt n && n <= 100) [ (cfg.settings.panelPassPercent or 50) (cfg.settings.intensity or 50) ];
      message = "Snowhush intensity and panelPassPercent must be percentages from 0 through 100.";
    } ];
    home.packages = [ cfg.package ];
    xdg.configFile."snowhush/managed".text = lib.concatLines settings;
    systemd.user.services.snowhush = lib.mkIf cfg.autostart {
      Unit = {
        Description = "Snowhush desktop snow";
        X-Restart-Triggers = [ (toString config.xdg.configFile."snowhush/managed".source) ];
        PartOf = [ config.wayland.systemd.target ];
        After = [ "graphical-session-pre.target" ];
      };
      Service = {
        ExecStart = lib.getExe cfg.package;
        Restart = "on-failure";
      };
      Install.WantedBy = [ config.wayland.systemd.target ];
    };
  };
}
