# frozen_string_literal: true

require 'json'
require 'open3'
require 'fileutils'
require 'tempfile'
require 'tmpdir'

module Extras
  FIELDS = %w[autoSpawn handoffContext maxAgents].freeze
  PROMPT_ID = 'kextra-board-health'
  LOCAL = 'kangentic.local.json'
  ROOT = File.expand_path('..', __dir__)

  class UniqueKeys < Hash
    def []=(key, value)
      raise 'Duplicate JSON key. Repair the file before editing.' if key?(key)
      super
    end
  end

  def self.parse(text)
    # Newer JSON parsers can populate Hash subclasses without calling []=.
    obj = JSON.parse(text, object_class: UniqueKeys, allow_duplicate_key: false)
    raise 'Expected a JSON object' unless obj.is_a?(Hash)
    # Convert back to ordinary hashes so edits can replace existing keys.
    JSON.parse(JSON.generate(obj))
  rescue JSON::ParserError
    raise 'Invalid JSON. No file content printed for privacy.'
  end

  def self.query(path, sql)
    raise 'Missing Kangentic database. Check --data and open the project in Kangentic first.' unless File.file?(path)
    out, _, status = Open3.capture3('sqlite3', '-readonly', '-json', path, sql)
    raise 'Cannot read registry or column schema. Check SQLite version and Kangentic data directory.' unless status.success?
    out.empty? ? [] : JSON.parse(out)
  end

  def self.boards(data)
    query(File.join(data, 'index.db'), 'SELECT id, name, path FROM projects ORDER BY name').map do |row|
      raise 'Unexpected project ID' unless row['id'].match?(/\A[a-zA-Z0-9_-]+\z/)
      Board.new(row['name'], row['path'], File.join(data, 'projects', "#{row['id']}.db"))
    end
  end

  def self.text(value)
    value.to_s.gsub(/[[:cntrl:]]/, '?')
  end

  def self.setting(key, raw)
    case key
    when 'maxAgents'
      return nil if raw == 'unlimited'
      return raw.to_i if raw.match?(/\A[1-9][0-9]{0,5}\z/)
    when 'autoSpawn', 'handoffContext'
      return raw == 'true' if %w[true false].include?(raw)
    end
    raise 'Expected autoSpawn=true/false, handoffContext=true/false or maxAgents=1..999999/unlimited'
  end

  class Board
    attr_reader :name, :dir, :database

    def initialize(name, path, database)
      @name = name
      @dir = path
      @database = database
    end

    def columns
      @columns ||= Extras.query(database, <<~SQL).map do |row|
        SELECT id, name, auto_spawn, handoff_context, max_agents FROM swimlanes
        WHERE is_archived = 0 AND is_ghost = 0 AND (role IS NULL OR role = '')
        ORDER BY position
      SQL
        raise 'Invalid column identity' unless row['id'].is_a?(String) && !row['id'].empty? && row['name'].is_a?(String)
        raise 'Unexpected column flags' unless %w[auto_spawn handoff_context].all? { |key| [0, 1].include?(row[key]) }
        limit = row['max_agents']
        raise 'Invalid agent limit' unless limit.nil? || (limit.is_a?(Integer) && limit.positive?)
        settings = { 'autoSpawn' => row['auto_spawn'] == 1,
                     'handoffContext' => row['handoff_context'] == 1, 'maxAgents' => limit }
        { id: row['id'], name: row['name'], settings: settings }
      end
    end

    def column(label)
      matches = columns.select { |col| col[:name] == label }
      raise "#{Extras.text(name)} needs exactly one active work column named #{Extras.text(label)}" unless matches.one?
      matches.first
    end
  end

  class Edit
    attr_reader :board, :changes, :path, :before

    def initialize(board)
      @board = board
      raise 'Project folder missing' unless board.dir.start_with?('/') && File.directory?(board.dir)
      folder = File.realpath(board.dir)
      raise 'Refusing to store project data inside this repository' if folder == ROOT || folder.start_with?(ROOT + '/')
      @path = File.join(folder, LOCAL)
      @before = read
      @data = Extras.parse(@before || '{}')
      @changes = []
    end

    def read
      raise 'Refusing a symlink or special file' if File.symlink?(path) || (File.exist?(path) && !File.file?(path))
      File.read(path, encoding: 'UTF-8') if File.exist?(path)
    end

    def prompt
      legacy = File.join(board.dir, '.kangentic', 'config.json')
      if !@data.key?('prompts') && File.file?(legacy) && Extras.parse(File.read(legacy)).key?('boardPrompts')
        raise 'Legacy prompts detected. Edit a saved prompt in Kangentic to migrate first.'
      end
      title, body = File.read(File.join(ROOT, 'prompts/board-health.md'), encoding: 'UTF-8').split("\n", 2)
      title = title.delete_prefix('# ').strip
      body = body.to_s.strip
      raise 'Invalid prompt' if title.empty? || title.length > 80 || body.empty? ||
                                body.encode('UTF-16LE').bytesize > 40_000 || body.match?(/[\x00-\x08\x0b-\x1f\x7f]/)
      entries = @data.fetch('prompts') { @data['prompts'] = [] }
      raise 'Malformed prompt list' unless entries.is_a?(Array) && entries.all?(Hash)
      owned = entries.select { |p| p['id'] == PROMPT_ID }
      raise 'Duplicate prompt ID' if owned.length > 1
      raise 'Prompt name already used by another entry' if entries.any? { |p| p['name'] == title && p['id'] != PROMPT_ID }
      fields = { 'id' => PROMPT_ID, 'name' => title, 'message' => body }
      if owned.empty?
        entries << fields
        changes << "Add #{title}"
      elsif owned.first.slice(*fields.keys) != fields
        raise 'Unexpected starter conflict' if owned.first.key?('starter')
        owned.first.merge!(fields)
        changes << "Update #{title}"
      end
    end

    def set(label, settings)
      col = board.column(label)
      rows = @data.fetch('columns') { @data['columns'] = [] }
      raise 'Malformed column overrides' unless rows.is_a?(Array) && rows.all?(Hash)
      matches = rows.select { |r| r['id'] == col[:id] }
      raise 'Duplicate local column ID' if matches.size > 1
      row = matches.first || { 'id' => col[:id] }
      settings.each do |key, value|
        old = row.fetch(key) { col[:settings].fetch(key) }
        next if old == value
        display = { nil => 'unlimited', true => 'on', false => 'off' }
        changes << "#{Extras.text(label)} / #{key}: #{display.fetch(old, old)} -> #{display.fetch(value, value)}"
        row[key] = value
      end
      rows << row if matches.empty? && row.size > 1
    end

    def copy(source)
      raise 'Cannot copy a board to itself' if source.dir == board.dir
      source.columns.each do |col|
        source.column(col[:name])
        if board.columns.any? { |target| target[:name] == col[:name] }
          set(col[:name], col[:settings])
        else
          puts "  Skip #{Extras.text(board.name)} / #{Extras.text(col[:name])} (no match)"
        end
      end
    end

    def check
      raise "File changed since preview. Run again." unless read == before
    end

    def write
      content = JSON.pretty_generate(@data) + "\n"
      Tempfile.create(['.kextra-', '.tmp'], File.dirname(path)) do |tmp|
        tmp.write(content)
        tmp.flush
        tmp.fsync
        check
        File.rename(tmp.path, path)
      end
      raise 'Write verification failed' unless read == content
    end
  end

  def self.finish(edits, apply: false, interactive: false)
    raise 'No boards selected' if edits.empty?
    raise 'Multiple boards share a configuration path' unless edits.map(&:path).uniq.length == edits.size
    edits.each do |edit|
      puts "#{text(edit.board.name)}: #{edit.changes.empty? ? 'unchanged' : edit.changes.join(', ')}"
    end
    pending = edits.reject { |e| e.changes.empty? }
    return puts('Already up to date.') if pending.empty?
    if interactive
      print "Quit Kangentic first. Type APPLY to change #{pending.size} board(s), or Enter to cancel: "
      apply = $stdin.gets&.chomp == 'APPLY'
    end
    return puts('Preview only. No changes written.') unless apply

    # Compare again before each rename as well, in case the app or an editor saved a change.
    pending.each(&:check)
    base = File.expand_path('~/.local/state/kangentic-extras/backups')
    FileUtils.mkdir_p(base, mode: 0o700)
    raise 'Unsafe backup directory' if File.realpath(base) == ROOT || File.realpath(base).start_with?(ROOT + '/')
    backup = Dir.mktmpdir(Time.now.utc.strftime('%Y%m%dT%H%M%SZ-'), base)
    puts "Backup: #{text(backup)}"
    manifest = pending.map.with_index do |edit, index|
      filename = edit.before ? "#{index}.json" : nil
      File.write(File.join(backup, filename), edit.before, perm: 0o600) if filename
      { path: edit.path, original: filename }
    end
    File.write(File.join(backup, 'manifest.json'), JSON.pretty_generate(manifest), perm: 0o600)
    pending.each do |edit|
      edit.write
      puts "Verified #{text(edit.board.name)}"
    end
  end
end
