import zlom_plugin


@zlom_plugin.command
def run(args, host):
    host.log("witaj startuje")
    kto = " ".join(args) if args else "świecie"
    return (0, f"witaj, {kto}!")


zlom_plugin.main()
