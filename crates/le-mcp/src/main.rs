fn main() {
    if let Err(e) = le_mcp::bridge() {
        eprintln!("LlandowEditor MCP: {e}");
        std::process::exit(1);
    }
}
